// SPDX-License-Identifier: GPL-3.0-or-later
//! Autostart reconciliation.
//!
//! `tauri-plugin-autostart` handles the actual XDG `.desktop` file under
//! `~/.config/autostart/` - this module just reconciles its on-disk state
//! with the `autostart` section of `config.yaml` on every launcher boot.
//!
//! Reconciliation rules:
//! - `enabled: true`  + entry absent          → enable
//! - `enabled: true`  + entry present, args differ → rewrite the entry
//! - `enabled: true`  + entry present, args match  → no-op
//! - `enabled: false` + entry present         → disable
//! - `enabled: false` + entry absent          → no-op
//!
//! The args are baked into the entry's `Exec=` line at `enable()` time, so
//! without the third rule an operator editing `autostart.args` would keep
//! the old args forever unless they toggled `enabled` off and on across two
//! separate boots.
//!
//! Errors from the plugin are logged but never propagated: autostart is a
//! convenience, not a critical path, and a failure here shouldn't keep the
//! launcher from booting.

use crate::config::AutostartConfig;
use std::path::{Path, PathBuf};
use tauri_plugin_autostart::ManagerExt;

pub fn reconcile(app: &tauri::AppHandle, cfg: &AutostartConfig) {
    let manager = app.autolaunch();
    let currently_enabled = match manager.is_enabled() {
        Ok(v) => v,
        Err(e) => {
            log::warn!("autostart: is_enabled() failed: {}", e);
            return;
        }
    };

    match (cfg.enabled, currently_enabled) {
        (true, false) => match manager.enable() {
            Ok(_) => log::info!(
                "autostart: registered .desktop entry (extra args: {:?})",
                cfg.args
            ),
            Err(e) => log::warn!("autostart: enable() failed: {}", e),
        },
        (false, true) => match manager.disable() {
            Ok(_) => log::info!("autostart: removed .desktop entry"),
            Err(e) => log::warn!("autostart: disable() failed: {}", e),
        },
        (true, true) => {
            let on_disk =
                entry_path(app).and_then(|p| exec_args(&std::fs::read_to_string(p).ok()?));
            match on_disk {
                Some(args) if args == cfg.args => {
                    log::debug!("autostart: already enabled with the configured args, no change")
                }
                other => {
                    log::info!(
                        "autostart: rewriting .desktop entry (args on disk: {:?}, configured: {:?})",
                        other,
                        cfg.args
                    );
                    // `enable()` truncates and rewrites the entry with the
                    // args the plugin was initialised with - i.e. the
                    // current `autostart.args` from the early config peek.
                    if let Err(e) = manager.enable() {
                        log::warn!("autostart: enable() failed while rewriting args: {}", e);
                    }
                }
            }
        }
        (false, false) => log::debug!("autostart: already disabled, no change"),
    }
}

/// Path of the XDG autostart entry written by the plugin:
/// `~/.config/autostart/<productName>.desktop`.
fn entry_path(app: &tauri::AppHandle) -> Option<PathBuf> {
    let name = &app.package_info().name;
    let home = std::env::var_os("HOME")?;
    Some(
        Path::new(&home)
            .join(".config/autostart")
            .join(format!("{name}.desktop")),
    )
}

/// Extracts the args from a `.desktop` entry's `Exec=` line.
///
/// `auto-launch` writes `Exec=<app path> <args…>` without any quoting, so
/// the whitespace-separated tokens after the first are the args. A launcher
/// path containing spaces would be misread here - but such a path already
/// breaks the entry itself, and the only consequence is one redundant
/// rewrite per boot.
fn exec_args(entry: &str) -> Option<Vec<String>> {
    entry
        .lines()
        .find_map(|l| l.strip_prefix("Exec="))
        .map(|exec| exec.split_whitespace().skip(1).map(String::from).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry_with_exec(exec: &str) -> String {
        format!(
            "[Desktop Entry]\nType=Application\nVersion=1.0\nName=SideLauncher\n\
             Comment=SideLauncherstartup script\nExec={exec}\n\
             StartupNotify=false\nTerminal=false"
        )
    }

    // Regression: `autostart.args` edits used to be invisible to a launcher
    // whose entry was already registered, so the comparison that drives the
    // rewrite has to see exactly what is on disk.
    #[test]
    fn exec_args_reads_the_args_after_the_binary_path() {
        let entry = entry_with_exec("/opt/SideLauncher.AppImage --log-level=info --foo");
        assert_eq!(
            exec_args(&entry),
            Some(vec!["--log-level=info".to_string(), "--foo".to_string()])
        );
    }

    #[test]
    fn exec_args_is_empty_for_a_bare_exec_line() {
        // auto-launch always writes a trailing space, even with no args.
        let entry = entry_with_exec("/opt/SideLauncher.AppImage ");
        assert_eq!(exec_args(&entry), Some(vec![]));
        let entry = entry_with_exec("/opt/SideLauncher.AppImage");
        assert_eq!(exec_args(&entry), Some(vec![]));
    }

    #[test]
    fn exec_args_returns_none_without_an_exec_line() {
        assert_eq!(exec_args("[Desktop Entry]\nType=Application\n"), None);
    }

    #[test]
    fn exec_args_matches_configured_args_only_when_identical() {
        let entry = entry_with_exec("/opt/SideLauncher.AppImage --log-level=info");
        let on_disk = exec_args(&entry).unwrap();
        assert_eq!(on_disk, vec!["--log-level=info".to_string()]);
        assert_ne!(on_disk, vec!["--log-level=debug".to_string()]);
        assert_ne!(on_disk, Vec::<String>::new());
    }
}
