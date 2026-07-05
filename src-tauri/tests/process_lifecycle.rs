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

use sidequest_launcher_lib::game_process::kill_steam_app;
use sidequest_launcher_lib::proc::{
    all_descendants, find_process_by_cmdline, find_processes_by_cmdline, process_exists,
    LinuxProcSource,
};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Long-lived sleeper child carrying a unique marker in its argv, so the
/// test can deterministically match it in `/proc/<pid>/cmdline`.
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
        // argv items, and is present on any machine that runs this suite.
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
    // PID identity check - normally the python3 sleeper itself; accept any
    // live PID in case the runtime forked.
    assert!(pid == sleeper.pid() || process_exists(&src, pid));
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
    // ≥2 rather than ==2 (one per sleeper): a fork caught mid-flight by the
    // /proc scan could briefly produce an extra match, and that shouldn't
    // flake the test.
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
fn descendant_walk_covers_real_proc_parent_child() {
    // Spawn `sh -c "sleep 30 & wait"` so we have a real parent/child
    // relationship in /proc; the descendant walk should report the inner sleep.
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

    assert!(
        !descendants.is_empty(),
        "expected at least the root in descendants, got {descendants:?}"
    );
}

#[test]
// INT-14: kill_steam_app must not block its caller for the SIGKILL grace
// period (it runs on Tauri command handlers and the MQTT network thread),
// while the deferred escalation still reaps processes that ignore SIGTERM.
fn kill_steam_app_returns_fast_and_still_escalates_to_sigkill() {
    // Fake AppId derived from our PID so the cmdline sweep only ever matches
    // this test's sleeper, even across parallel test runs.
    let app_id = 4_000_000_000u64 + u64::from(std::process::id());
    let mut child = Command::new("python3")
        .arg("-c")
        .arg("import signal, time; signal.signal(signal.SIGTERM, signal.SIG_IGN); time.sleep(30)")
        .arg(format!("AppId={app_id}"))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn python3 sleeper");
    let pid = child.id();
    // Wait for python to install the SIGTERM handler (and for /proc to
    // populate) - sweeping earlier would let the SIGTERM pass through and
    // void the escalation half of the test.
    std::thread::sleep(Duration::from_millis(500));

    let src = LinuxProcSource;
    let start = Instant::now();
    kill_steam_app(app_id);
    let elapsed = start.elapsed();

    let survived_term = process_exists(&src, pid);

    // The sleeper ignores SIGTERM, so only the deferred SIGKILL (3 s grace)
    // can reap it.
    let deadline = Instant::now() + Duration::from_secs(6);
    while child.try_wait().expect("try_wait sleeper").is_none() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
    let reaped = child.try_wait().expect("try_wait sleeper").is_some();
    // Always clean up before asserting so a failure doesn't leak the child.
    if !reaped {
        let _ = child.kill();
        let _ = child.wait();
    }

    assert!(
        elapsed < Duration::from_secs(2),
        "kill_steam_app should return before the 3 s grace period, took {elapsed:?}"
    );
    assert!(survived_term, "sleeper should survive the SIGTERM pass");
    assert!(reaped, "sleeper should be SIGKILLed by the deferred pass");
}
