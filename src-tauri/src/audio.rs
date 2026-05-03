// SPDX-License-Identifier: GPL-3.0-or-later
//! Default-sink volume control via `pactl` (PulseAudio / PipeWire). Kept out
//! of `commands.rs` so the Tauri command layer stays a thin, declarative
//! wrapper around system concerns.

use crate::types::LauncherError;
use crate::util::run_with_timeout;
use std::process::{Command, Stdio};
use std::time::Duration;

/// `pactl` talks to the sound daemon over a socket and blocks indefinitely
/// if the daemon is wedged - which happens often enough on PipeWire that a
/// volume tweak must never be able to hang the caller forever. The calls
/// themselves are local IPC and return in single-digit milliseconds when
/// the daemon is healthy.
const PACTL_TIMEOUT: Duration = Duration::from_secs(3);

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
}
