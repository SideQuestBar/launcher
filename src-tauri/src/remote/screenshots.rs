// SPDX-License-Identifier: GPL-3.0-or-later
//! Screenshots of the running game, taken while a player is signed in.
//!
//! The capture is an external command (`remote.player.screenshotCommand`,
//! Spectacle in background mode by default) that writes one JPEG; the file
//! then goes to the upload queue ([`super::uploads`]).

use crate::util::{run_with_timeout, sanitize_child_env};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

const CAPTURE_TIMEOUT: Duration = Duration::from_secs(15);

/// `template` with `{file}` replaced by `file`; the path is appended when the
/// template has no placeholder.
pub fn build_command(template: &[String], file: &Path) -> Option<Vec<String>> {
    template.first().filter(|p| !p.trim().is_empty())?;
    let file = file.to_string_lossy();
    let mut argv: Vec<String> = template
        .iter()
        .map(|a| a.replace("{file}", &file))
        .collect();
    if !template.iter().any(|a| a.contains("{file}")) {
        argv.push(file.into_owned());
    }
    Some(argv)
}

/// Removes captures a crash or a failed enqueue left in `dir` (they are moved
/// into the upload queue as soon as they are taken).
pub fn remove_leftovers(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_type().is_ok_and(|t| t.is_file()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Runs the capture command into a new file under `dir`; returns the file.
pub fn capture(template: &[String], dir: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let file = dir.join(format!("{}.jpg", uuid::Uuid::new_v4()));
    let argv = build_command(template, &file).ok_or("screenshotCommand is empty")?;
    let mut cmd = Command::new(&argv[0]);
    sanitize_child_env(&mut cmd);
    cmd.args(&argv[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // A command that timed out may have left a partial file.
    let (status, _) = run_with_timeout(&mut cmd, CAPTURE_TIMEOUT).map_err(|e| {
        let _ = std::fs::remove_file(&file);
        format!("{}: {e}", argv[0])
    })?;
    let size = std::fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
    if !status.success() || size == 0 {
        let _ = std::fs::remove_file(&file);
        return Err(format!("{} produced no image ({status})", argv[0]));
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn the_placeholder_is_replaced_or_the_file_appended() {
        let f = Path::new("/tmp/a b.jpg");
        assert_eq!(
            build_command(&s(&["spectacle", "-b", "-o", "{file}"]), f).unwrap(),
            s(&["spectacle", "-b", "-o", "/tmp/a b.jpg"])
        );
        assert_eq!(
            build_command(&s(&["grim"]), f).unwrap(),
            s(&["grim", "/tmp/a b.jpg"])
        );
        assert!(build_command(&[], f).is_none());
        assert!(build_command(&s(&[" "]), f).is_none());
    }

    #[test]
    fn capture_keeps_the_file_the_command_wrote() {
        let dir = tempfile::TempDir::new().unwrap();
        let ok = capture(
            &s(&["sh", "-c", "printf jpeg > \"$0\"", "{file}"]),
            dir.path(),
        )
        .unwrap();
        assert_eq!(std::fs::read(&ok).unwrap(), b"jpeg");

        let err = capture(&s(&["true"]), dir.path()).unwrap_err();
        assert!(err.contains("produced no image"), "{err}");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
