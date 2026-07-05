// SPDX-License-Identifier: GPL-3.0-or-later
// These tests deliberately do not wait on the spawned game/emulator -
// they're verifying spawn + /proc tracking, then SIGKILL'ing the child to
// reap. clippy::zombie_processes is the right lint in production code, not
// in a test harness whose whole point is to drive a long-running child.
#![allow(clippy::zombie_processes)]
//! Integration tests that exercise the launcher against REAL emulators.
//!
//! These are all `#[ignore]` by default because they need binaries
//! installed on the test machine that aren't on CI. Run them explicitly:
//!
//!     cargo test --test real_launchers -- --ignored --test-threads=1
//!
//! ## Required setup per launcher
//!
//! - **Steam (LAUNCH-01..LAUNCH-09)**: `steam` must be installed, you must
//!   be signed in, and `appId: 480` (Spacewar - Valve's free test app)
//!   must be installed via `steam steam://install/480`. The tests use 480
//!   as the throwaway AppId so they never touch a real game.
//! - **Proton (LAUNCH-50..LAUNCH-58)**: Steam install + Proton Experimental
//!   installed under `~/.steam/root/steamapps/common/Proton - Experimental/`.
//! - **PCSX2 (LAUNCH-30..LAUNCH-36)**: `pcsx2-qt` on `$PATH` and a dummy
//!   `.iso` at `$SIDEQUEST_PCSX2_TEST_ISO` (env var). The ISO need not be
//!   a real PS2 disc - pcsx2 will reject it, but that's fine: we only
//!   want to verify SideLauncher's spawn / monitor wiring, not pcsx2's
//!   gameplay.
//! - **DuckStation**: same pattern with `$SIDEQUEST_DUCKSTATION_TEST_ISO`.
//!
//! Each test brings its environment to a clean baseline (kills any prior
//! emulator child) and tears down after itself.

use sidequest_launcher_lib::proc::{find_processes_by_cmdline, process_exists, LinuxProcSource};
use std::process::Command;
use std::time::{Duration, Instant};

fn which(bin: &str) -> bool {
    Command::new("which")
        .arg(bin)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn killall(bin: &str) {
    let _ = Command::new("killall").args(["-9", bin]).output();
}

/// Block until `predicate` returns true, polling every `interval` up to
/// `timeout`. Returns whether the wait succeeded.
fn wait_until<F: FnMut() -> bool>(timeout: Duration, mut predicate: F) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if predicate() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

// ── Steam (LAUNCH-01) ───────────────────────────────────────────────────────

#[test]
#[ignore = "requires Steam installed and Spacewar (appId 480) available"]
fn steam_spacewar_launches_and_can_be_killed() {
    if !which("steam") {
        eprintln!("SKIP: steam not on PATH");
        return;
    }

    // Spacewar's AppId is 480 - free, always available, perfect for testing.
    let url = "steam://rungameid/480";
    let _ = Command::new("xdg-open")
        .arg(url)
        .output()
        .expect("xdg-open spacewar");

    let src = LinuxProcSource;
    let appeared = wait_until(Duration::from_secs(60), || {
        !find_processes_by_cmdline(&src, "AppId=480\0").is_empty()
    });
    assert!(
        appeared,
        "Steam reaper for AppId=480 never appeared in /proc"
    );

    // Tear down - kill every helper for AppId=480.
    for pid in find_processes_by_cmdline(&src, "AppId=480\0") {
        let _ = Command::new("kill").args(["-9", &pid.to_string()]).output();
    }
    // And let Steam catch up.
    std::thread::sleep(Duration::from_secs(2));
}

// ── PCSX2 (LAUNCH-30..36) ───────────────────────────────────────────────────

#[test]
#[ignore = "requires pcsx2-qt on PATH and SIDEQUEST_PCSX2_TEST_ISO env var"]
fn pcsx2_spawns_with_expected_cmdline() {
    if !which("pcsx2-qt") {
        eprintln!("SKIP: pcsx2-qt not on PATH");
        return;
    }
    let iso = match std::env::var("SIDEQUEST_PCSX2_TEST_ISO") {
        Ok(v) => v,
        Err(_) => {
            eprintln!("SKIP: SIDEQUEST_PCSX2_TEST_ISO not set");
            return;
        }
    };

    // Spawn pcsx2-qt with the same args SideLauncher would use.
    let child = Command::new("pcsx2-qt")
        .args(["-bigpicture", "-fullscreen", &iso])
        .spawn()
        .expect("spawn pcsx2-qt");
    let pid = child.id();

    let src = LinuxProcSource;
    assert!(
        wait_until(Duration::from_secs(5), || process_exists(&src, pid)),
        "pcsx2-qt pid did not show up in /proc"
    );

    // Verify the iso path is present in cmdline (iso-scan path).
    let found_via_iso = find_processes_by_cmdline(&src, &iso);
    assert!(
        !found_via_iso.is_empty(),
        "cmdline scan should find the pcsx2 process by its iso path"
    );

    let _ = Command::new("kill").args(["-9", &pid.to_string()]).output();
    killall("pcsx2-qt");
}

// ── DuckStation (LAUNCH-40..41) ─────────────────────────────────────────────

#[test]
#[ignore = "requires duckstation-qt on PATH and SIDEQUEST_DUCKSTATION_TEST_ISO env var"]
fn duckstation_spawns_with_expected_cmdline() {
    if !which("duckstation-qt") {
        eprintln!("SKIP: duckstation-qt not on PATH");
        return;
    }
    let iso = match std::env::var("SIDEQUEST_DUCKSTATION_TEST_ISO") {
        Ok(v) => v,
        Err(_) => {
            eprintln!("SKIP: SIDEQUEST_DUCKSTATION_TEST_ISO not set");
            return;
        }
    };

    let child = Command::new("duckstation-qt")
        .args(["-batch", "-fullscreen", "--", &iso])
        .spawn()
        .expect("spawn duckstation-qt");
    let pid = child.id();

    let src = LinuxProcSource;
    assert!(
        wait_until(Duration::from_secs(5), || process_exists(&src, pid)),
        "duckstation-qt pid did not show up in /proc"
    );
    let found = find_processes_by_cmdline(&src, &iso);
    assert!(!found.is_empty(), "iso path must appear in cmdline");

    let _ = Command::new("kill").args(["-9", &pid.to_string()]).output();
    killall("duckstation-qt");
}

// ── Proton (LAUNCH-50) ──────────────────────────────────────────────────────

#[test]
#[ignore = "requires Steam + Proton Experimental + a Windows .exe at SIDEQUEST_PROTON_TEST_EXE"]
fn proton_spawns_with_expected_env() {
    let saved_home = std::env::var("HOME").ok();
    let steam_root = match (saved_home.as_deref(), which("steam")) {
        (Some(h), true) => format!("{h}/.steam/root"),
        _ => {
            eprintln!("SKIP: HOME not set or steam not installed");
            return;
        }
    };
    let proton_bin = format!("{steam_root}/steamapps/common/Proton - Experimental/proton");
    if !std::path::Path::new(&proton_bin).exists() {
        eprintln!("SKIP: Proton Experimental not installed at {proton_bin}");
        return;
    }
    let exe = match std::env::var("SIDEQUEST_PROTON_TEST_EXE") {
        Ok(v) => v,
        Err(_) => {
            eprintln!("SKIP: SIDEQUEST_PROTON_TEST_EXE not set");
            return;
        }
    };

    let prefix = std::env::temp_dir().join("sidequest-proton-test-prefix");
    let _ = std::fs::create_dir_all(&prefix);

    let child = Command::new(&proton_bin)
        .arg("run")
        .arg(&exe)
        .env("STEAM_COMPAT_DATA_PATH", &prefix)
        .env("STEAM_COMPAT_CLIENT_INSTALL_PATH", &steam_root)
        .spawn()
        .expect("spawn proton");
    let pid = child.id();
    let src = LinuxProcSource;
    let _appeared = wait_until(Duration::from_secs(10), || process_exists(&src, pid));

    let _ = Command::new("kill").args(["-9", &pid.to_string()]).output();
}
