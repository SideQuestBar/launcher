// SPDX-License-Identifier: GPL-3.0-or-later
//! Side-effecting system actions (`restart`, `reboot`, `shutdown`) behind a
//! trait so [`crate::mqtt::dispatch_action`] is testable without actually
//! restarting the Tauri runtime or shelling out to `systemctl`.
//!
//! Production wiring uses [`RealActionEffects`], which holds an
//! [`AppHandle`] and shells out for the system actions. Tests substitute a
//! `RecordingEffects { calls: Mutex<Vec<&'static str>> }` and assert which
//! variants were invoked.

use std::process::Command;
use tauri::AppHandle;

/// The three destructive actions an MQTT command can trigger. Kept narrow on
/// purpose: anything that already returns a `Result` and doesn't change the
/// world stays on `AppHandle` directly.
pub trait ActionEffects: Send + Sync {
    /// Restart the launcher binary in-process (Tauri's
    /// [`AppHandle::restart`]). Returns never on the production impl.
    fn restart_launcher(&self);

    /// Ask `systemd` to reboot the machine.
    fn reboot_system(&self);

    /// Ask `systemd` to power off the machine.
    fn shutdown_system(&self);
}

/// Production impl: shells out to `systemctl` and calls
/// [`AppHandle::restart`] for the in-process restart.
pub struct RealActionEffects {
    app_handle: AppHandle,
}

impl RealActionEffects {
    pub fn new(app_handle: AppHandle) -> Self {
        Self { app_handle }
    }
}

impl ActionEffects for RealActionEffects {
    fn restart_launcher(&self) {
        // `AppHandle::restart` returns `!` on Tauri 2; the call never returns.
        self.app_handle.restart();
    }

    fn reboot_system(&self) {
        if let Err(e) = Command::new("systemctl").arg("reboot").spawn() {
            log::warn!("systemctl reboot spawn failed: {}", e);
        }
    }

    fn shutdown_system(&self) {
        if let Err(e) = Command::new("systemctl").arg("poweroff").spawn() {
            log::warn!("systemctl poweroff spawn failed: {}", e);
        }
    }
}
