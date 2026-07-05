// SPDX-License-Identifier: GPL-3.0-or-later
//! Default-sink volume control via `pactl` (PulseAudio / PipeWire). Kept out
//! of `commands.rs` so the Tauri command layer stays a thin, declarative
//! wrapper around system concerns.

use crate::types::LauncherError;

/// Returns the current default-sink volume as a percentage (0-100).
pub fn get_sink_volume() -> Result<u32, LauncherError> {
    let output = std::process::Command::new("pactl")
        .args(["get-sink-volume", "@DEFAULT_SINK@"])
        .output()?;
    if !output.status.success() {
        return Err(LauncherError::Other(format!(
            "pactl get-sink-volume exited with status {}",
            output.status
        )));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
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
    let status = std::process::Command::new("pactl")
        .args(["set-sink-volume", "@DEFAULT_SINK@", &format!("{}%", level)])
        .status()
        .map_err(LauncherError::from)?;
    if !status.success() {
        return Err(LauncherError::Other(format!(
            "pactl set-sink-volume exited with status {status}"
        )));
    }
    Ok(())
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
