// SPDX-License-Identifier: GPL-3.0-or-later
//! Autostart reconciliation.
//!
//! `tauri-plugin-autostart` handles the actual XDG `.desktop` file under
//! `~/.config/autostart/` - this module just reconciles its on-disk state
//! with `autostart.enabled` in `config.yaml` on every launcher boot.
//!
//! Reconciliation rules:
//! - `enabled: true`  + entry absent  → enable
//! - `enabled: true`  + entry present → no-op (don't re-register every boot)
//! - `enabled: false` + entry present → disable
//! - `enabled: false` + entry absent  → no-op
//!
//! Errors from the plugin are logged but never propagated: autostart is a
//! convenience, not a critical path, and a failure here shouldn't keep the
//! launcher from booting.

use crate::config::AutostartConfig;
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
        (true, true) => log::debug!("autostart: already enabled, no change"),
        (false, false) => log::debug!("autostart: already disabled, no change"),
    }
}
