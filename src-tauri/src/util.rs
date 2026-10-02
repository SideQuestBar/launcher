// SPDX-License-Identifier: GPL-3.0-or-later
//! Small cross-module helpers: poison-recovering mutex locking, raw signal
//! delivery, and bounded subprocess waits.

use std::io::Read;
use std::process::{Command, ExitStatus};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Lock a mutex, recovering its inner value if the mutex was poisoned by a
/// panic in a sibling thread. Used by the MQTT threads and every watcher's
/// cleanup tail - a poisoned lock there used to crash the watcher silently
/// and leave the UI stuck on the Playing screen forever. We'd rather log
/// and keep going than drag the whole launcher down.
pub fn lock_or_recover<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| {
        log::warn!("recovered from poisoned mutex");
        e.into_inner()
    })
}

fn kill_raw(target: i32, sig: i32) -> std::io::Result<()> {
    // SAFETY: kill(2) has no memory-safety preconditions; any pid/sig
    // combination is valid to *call*, errors come back via errno.
    if unsafe { libc::kill(target, sig) } == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// Send `sig` to a single process. Direct kill(2) instead of forking
/// `/usr/bin/kill`: no process spawn per signal, and the caller gets a real
/// errno (ESRCH = already gone, EPERM = not ours) instead of a status code.
pub fn signal_pid(pid: u32, sig: i32) -> std::io::Result<()> {
    // Both degenerate ids turn a single-process kill into a *group* kill:
    // `kill(0, sig)` targets the launcher's own process group, and any
    // value above `i32::MAX` wraps to a negative `i32`, which kill(2)
    // reads as a pgid. This sits on the SIGKILL path - fail instead.
    if pid == 0 || pid > i32::MAX as u32 {
        return Err(std::io::Error::from(std::io::ErrorKind::InvalidInput));
    }
    kill_raw(pid as i32, sig)
}

/// Send `sig` to every member of a process group.
pub fn signal_pgid(pgid: u32, sig: i32) -> std::io::Result<()> {
    // Guard the degenerate ids: `kill(-0, sig)` == `kill(0, sig)` would
    // signal the launcher's own process group, and a value above `i32::MAX`
    // wraps negative, so the negation turns the group kill into a
    // single-process kill of an unrelated pid. This sits on the SIGKILL
    // path - fail instead.
    if pgid == 0 || pgid > i32::MAX as u32 {
        return Err(std::io::Error::from(std::io::ErrorKind::InvalidInput));
    }
    kill_raw(-(pgid as i32), sig)
}

const WAIT_POLL_INTERVAL: Duration = Duration::from_millis(20);

/// Spawn `cmd`, wait up to `timeout` for it, and return its exit status plus
/// captured stdout (empty unless the caller piped it). A child that overruns
/// the deadline is killed and reaped so it can't linger as a zombie.
///
/// Every helper binary the launcher shells out to (`pactl`, `hyprctl`,
/// `swaymsg`, `qdbus`, `wmctrl`) talks to a daemon over a socket and blocks
/// for as long as that daemon is wedged, and the callers are Tauri command
/// handlers and the MQTT network thread.
///
/// stdout is drained only after the child exits, which is fine for the
/// handful of short lines these tools print but would deadlock on a command
/// that fills the 64 KiB pipe buffer.
pub fn run_with_timeout(
    cmd: &mut Command,
    timeout: Duration,
) -> std::io::Result<(ExitStatus, String)> {
    let mut child = cmd.spawn()?;
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut stdout = String::new();
                if let Some(mut pipe) = child.stdout.take() {
                    let _ = pipe.read_to_string(&mut stdout);
                }
                return Ok((status, stdout));
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(WAIT_POLL_INTERVAL),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    format!("timed out after {timeout:?}"),
                ));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signal_pid_zero_probe_succeeds_on_own_process() {
        // Signal 0 performs the permission/existence check without
        // delivering anything - safe to aim at ourselves.
        assert!(signal_pid(std::process::id(), 0).is_ok());
    }

    #[test]
    fn signal_pgid_rejects_zero() {
        assert!(signal_pgid(0, 0).is_err());
    }

    #[test]
    fn signal_pgid_rejects_ids_above_i32_max() {
        // `-(u32::MAX as i32)` is 1: without the guard this would signal
        // pid 1 instead of failing.
        for pgid in [i32::MAX as u32 + 1, u32::MAX] {
            let err = signal_pgid(pgid, 0).unwrap_err();
            assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
        }
    }

    #[test]
    fn signal_pid_rejects_zero() {
        // kill(0, sig) would signal the launcher's own process group.
        let err = signal_pid(0, 0).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
    }

    #[test]
    fn signal_pid_rejects_ids_above_i32_max() {
        // Regression: `pid as i32` wrapped negative here, silently turning a
        // single-process kill into a process-group kill.
        for pid in [i32::MAX as u32 + 1, u32::MAX] {
            let err = signal_pid(pid, 0).unwrap_err();
            assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
        }
    }

    #[test]
    fn signal_pid_reports_esrch_for_nonexistent_pid() {
        // i32::MAX - 1 is far above kernel.pid_max (default 4194304), so it
        // can never be a live PID. (Values that don't fit i32 would wrap
        // into negative pgid targets - PIDs never exceed i32 on Linux.)
        let err = signal_pid((i32::MAX - 1) as u32, 0).unwrap_err();
        assert_eq!(err.raw_os_error(), Some(libc::ESRCH));
    }

    // The two tests below spawn real coreutils binaries (`echo`, `sleep`),
    // which are present on every target the launcher supports.

    #[test]
    fn run_with_timeout_returns_status_and_stdout_for_a_fast_command() {
        let mut cmd = Command::new("echo");
        cmd.arg("hello").stdout(std::process::Stdio::piped());
        let (status, stdout) = run_with_timeout(&mut cmd, Duration::from_secs(5)).unwrap();
        assert!(status.success());
        assert_eq!(stdout.trim(), "hello");
    }

    #[test]
    fn run_with_timeout_kills_a_hung_child() {
        let mut cmd = Command::new("sleep");
        cmd.arg("30");
        let started = Instant::now();
        let err = run_with_timeout(&mut cmd, Duration::from_millis(100)).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "timeout should fire promptly, took {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn lock_or_recover_recovers_from_poisoned_mutex() {
        use std::sync::Arc;
        let m = Arc::new(Mutex::new(0_u32));
        let mc = Arc::clone(&m);
        let _ = std::thread::spawn(move || {
            let mut guard = mc.lock().unwrap();
            *guard = 7;
            panic!("intentional poison");
        })
        .join();
        assert!(m.is_poisoned());
        assert_eq!(*lock_or_recover(&m), 7);
    }
}
