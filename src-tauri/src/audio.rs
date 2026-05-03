// SPDX-License-Identifier: GPL-3.0-or-later
//! Default-sink volume control via `pactl` (PulseAudio / PipeWire). Kept out
//! of `commands.rs` so the Tauri command layer stays a thin, declarative
//! wrapper around system concerns.

use crate::types::LauncherError;
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// `pactl` talks to the sound daemon over a socket and blocks indefinitely
/// if the daemon is wedged - which happens often enough on PipeWire that a
/// volume tweak must never be able to hang the caller forever. The calls
/// themselves are local IPC and return in single-digit milliseconds when
/// the daemon is healthy.
const PACTL_TIMEOUT: Duration = Duration::from_secs(3);

/// Poll interval while waiting for the child. Runs on a blocking worker
/// (see `commands::blocking`), never on an async runtime thread.
const WAIT_POLL_INTERVAL: Duration = Duration::from_millis(20);

/// Returns the current default-sink volume as a percentage (0-100).
pub fn get_sink_volume() -> Result<u32, LauncherError> {
    let stdout = run_pactl(&["get-sink-volume", "@DEFAULT_SINK@"])?;
    parse_pactl_volume(&stdout).ok_or_else(|| {
        LauncherError::Other(format!(
            "Failed to parse volume from pactl output: {}",
            stdout
        ))
    })
}

/// Sets the default-sink volume to the given percentage (clamped 0-100).
pub fn set_sink_volume(level: u32) -> Result<(), LauncherError> {
    let level = level.min(100);
    run_pactl(&["set-sink-volume", "@DEFAULT_SINK@", &format!("{}%", level)])?;
    Ok(())
}

/// Runs `pactl` with a hard timeout and returns its stdout.
fn run_pactl(args: &[&str]) -> Result<String, LauncherError> {
    let mut cmd = Command::new("pactl");
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let (status, stdout) = run_with_timeout(&mut cmd, PACTL_TIMEOUT)
        .map_err(|e| LauncherError::Other(format!("pactl {}: {}", args[0], e)))?;
    if !status.success() {
        return Err(LauncherError::Other(format!(
            "pactl {} exited with status {}",
            args[0], status
        )));
    }
    Ok(stdout)
}

/// Spawn `cmd`, wait up to `timeout` for it, and return its exit status plus
/// captured stdout. A child that overruns the deadline is killed and reaped
/// so it can't linger as a zombie.
///
/// stdout is drained only after the child exits, which is fine for the
/// handful of short lines `pactl` prints but would deadlock on a command
/// that fills the 64 KiB pipe buffer.
fn run_with_timeout(
    cmd: &mut Command,
    timeout: Duration,
) -> std::io::Result<(std::process::ExitStatus, String)> {
    let mut child = cmd.spawn()?;
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait()? {
            Some(status) => {
                let mut stdout = String::new();
                if let Some(mut pipe) = child.stdout.take() {
                    let _ = pipe.read_to_string(&mut stdout);
                }
                return Ok((status, stdout));
            }
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    format!("timed out after {timeout:?}"),
                ));
            }
            None => std::thread::sleep(WAIT_POLL_INTERVAL),
        }
    }
}

/// Extracts the first percentage from pactl's sink-volume output, e.g.
/// `Volume: front-left: 65536 /  100% / 0.00 dB, ...`.
fn parse_pactl_volume(stdout: &str) -> Option<u32> {
    stdout
        .split_whitespace()
        .find(|s| s.ends_with('%'))
        .and_then(|s| s.trim_end_matches('%').parse::<u32>().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_pactl_volume_reads_first_percentage() {
        let out =
            "Volume: front-left: 42598 /  65% / -11.27 dB,   front-right: 42598 /  65% / -11.27 dB";
        assert_eq!(parse_pactl_volume(out), Some(65));
    }

    #[test]
    fn parse_pactl_volume_handles_missing_percentage() {
        assert_eq!(parse_pactl_volume("no volume here"), None);
        assert_eq!(parse_pactl_volume(""), None);
    }

    // The two tests below spawn real coreutils binaries (`echo`, `sleep`),
    // which are present on every target the launcher supports.

    #[test]
    fn run_with_timeout_returns_status_and_stdout_for_a_fast_command() {
        let mut cmd = Command::new("echo");
        cmd.arg("Volume: front-left: 42598 /  65% / -11.27 dB")
            .stdout(Stdio::piped());
        let (status, stdout) = run_with_timeout(&mut cmd, Duration::from_secs(5)).unwrap();
        assert!(status.success());
        assert_eq!(parse_pactl_volume(&stdout), Some(65));
    }

    #[test]
    fn run_with_timeout_kills_a_hung_child() {
        // Stands in for `pactl` against a wedged PipeWire daemon: without
        // the deadline this call never returns.
        let mut cmd = Command::new("sleep");
        cmd.arg("30").stdout(Stdio::piped());
        let started = Instant::now();
        let err = run_with_timeout(&mut cmd, Duration::from_millis(100)).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "timeout should fire promptly, took {:?}",
            started.elapsed()
        );
    }
}
