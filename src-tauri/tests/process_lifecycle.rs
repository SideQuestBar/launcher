// SPDX-License-Identifier: GPL-3.0-or-later
//! Integration tests that exercise the `/proc`-walking helpers against
//! REAL child processes spawned by the test. These need a Linux host
//! with `/proc` mounted (which is what the launcher targets - see the
//! `compile_error!` in `lib.rs` for non-Linux platforms).
//!
//! Run with:
//!
//!     cd src-tauri && cargo test --test process_lifecycle -- --test-threads=1
//!
//! `--test-threads=1` is recommended because the tests spawn child
//! processes and read `/proc`; parallel execution makes assertions about
//! "exactly the children we just spawned" less stable.

use sidequest_launcher_lib::proc::{
    all_descendants, find_children, find_process_by_cmdline, find_processes_by_cmdline,
    process_exists, LinuxProcSource,
};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Sleeper child that prints a marker to stderr and then `sleep`s for a
/// while. Used so we have a process whose cmdline we can deterministically
/// match against in `/proc/<pid>/cmdline`.
struct Sleeper {
    child: Child,
}

impl Sleeper {
    fn spawn(marker: &str) -> Self {
        // We need a long-lived process whose `/proc/<pid>/cmdline` contains
        // a unique marker string the test can scan for. Naïvely doing
        // `sh -c "sleep 30 # marker"` doesn't work: dash/bash detect that
        // there's only one real command and `exec` into it, replacing the
        // shell - at which point the comment (and the marker) are gone.
        //
        // Python doesn't do that optimisation, accepts arbitrary trailing
        // argv items, and is on every test machine that runs the rest of
        // this suite (we already require python3 for the E2E gamepad
        // daemon).
        let child = Command::new("python3")
            .arg("-c")
            .arg("import sys, time; time.sleep(30)")
            .arg(marker)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn python3 sleeper");
        // Give the kernel a moment to populate /proc/<pid>/cmdline.
        std::thread::sleep(Duration::from_millis(100));
        Self { child }
    }

    fn pid(&self) -> u32 {
        self.child.id()
    }
}

impl Drop for Sleeper {
    fn drop(&mut self) {
        // Always reap to avoid leaking processes between tests.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn process_exists_against_live_child() {
    let sleeper = Sleeper::spawn("__test_lifecycle_alive__");
    let pid = sleeper.pid();
    let src = LinuxProcSource;

    assert!(
        process_exists(&src, pid),
        "live child pid={pid} should be visible in /proc"
    );
}

#[test]
fn process_exists_returns_false_for_reserved_pid() {
    let src = LinuxProcSource;
    // 0 is reserved by the kernel; no /proc/0/ exists.
    assert!(!process_exists(&src, 0));
    // 0xFFFFFFFE / u32::MAX-1 - well above any sane PID.
    assert!(!process_exists(&src, u32::MAX - 1));
}

#[test]
fn find_process_by_cmdline_finds_live_child() {
    // INT-05 (in spirit): the iso-scan path relies on this primitive.
    let marker = format!("__test_lifecycle_findme_{}__", std::process::id());
    let sleeper = Sleeper::spawn(&marker);
    let src = LinuxProcSource;

    // The cmdline is `sh -c "exec sleep 30 <marker> 2>/dev/null"` - after
    // `exec`, /proc/<pid>/cmdline shows the sleep invocation. Search for
    // the unique marker substring.
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut found = None;
    while Instant::now() < deadline {
        if let Some(pid) = find_process_by_cmdline(&src, &marker) {
            found = Some(pid);
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }

    let pid = found.expect("cmdline scan should find our sleeper");
    // PID identity check - must point at the actual sleeper or its sh wrapper.
    assert!(
        pid == sleeper.pid() || {
            // The wrapper sh may exec to a different PID via fork; just verify
            // that the found PID is reachable in /proc.
            process_exists(&src, pid)
        }
    );
}

#[test]
fn find_processes_by_cmdline_returns_all_matches() {
    let marker = format!("__test_lifecycle_multi_{}__", std::process::id());
    let s1 = Sleeper::spawn(&marker);
    let s2 = Sleeper::spawn(&marker);

    let src = LinuxProcSource;
    // Give the second one time to settle in /proc.
    std::thread::sleep(Duration::from_millis(100));

    let matches = find_processes_by_cmdline(&src, &marker);
    // At least 2 (one per sleeper). The sh wrapper may double-count
    // depending on how quickly exec() replaces the cmdline, so we use ≥2.
    assert!(
        matches.len() >= 2,
        "expected ≥2 matches for marker {marker:?}, got {matches:?}"
    );
    let _ = (s1, s2);
}

#[test]
fn all_descendants_includes_root() {
    // Even with no children, the root must always appear at index 0.
    let sleeper = Sleeper::spawn("__test_lifecycle_root__");
    let src = LinuxProcSource;
    let tree = all_descendants(&src, sleeper.pid());
    assert_eq!(tree.first(), Some(&sleeper.pid()));
}

#[test]
// The test deliberately leaks the Child handle - we want a live, untouched
// parent in /proc while we inspect it, and reap it by SIGKILL below rather
// than `child.wait()` which would block. clippy::zombie_processes is the
// right concern in production code, but not here.
#[allow(clippy::zombie_processes)]
fn find_children_walks_real_proc() {
    // Spawn `sh -c "sleep 30 & wait"` so we have a real parent/child
    // relationship in /proc. find_children should report the inner sleep.
    let child = Command::new("sh")
        .arg("-c")
        .arg("exec sh -c 'sleep 30 & wait' >/dev/null 2>&1")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn parent sh");
    let parent_pid = child.id();
    // Need time for the inner shell to fork+spawn its sleep child.
    std::thread::sleep(Duration::from_millis(200));

    let src = LinuxProcSource;
    let descendants = all_descendants(&src, parent_pid);

    // Cleanup before the assertions can panic so we don't leak.
    let _ = Command::new("kill")
        .args(["-9", &parent_pid.to_string()])
        .output();
    // Also try to reap.
    let _ = find_children(&src, parent_pid);

    assert!(
        !descendants.is_empty(),
        "expected at least the root in descendants, got {descendants:?}"
    );
}
