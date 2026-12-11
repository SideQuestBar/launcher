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
    /// [`AppHandle::restart`]). The production impl returns and restarts a
    /// moment later - see [`RESTART_DELAY`].
    fn restart_launcher(&self);

    /// Close the launcher, leaving the desktop (maintenance on the machine).
    /// Like the restart, a moment later.
    fn quit_launcher(&self);

    /// Ask `systemd` to reboot the machine.
    fn reboot_system(&self);

    /// Ask `systemd` to power off the machine.
    fn shutdown_system(&self);
}

/// How long a restart waits for what was just queued (the MQTT ack of the
/// command that asked for it) to go out.
const RESTART_DELAY: std::time::Duration = std::time::Duration::from_millis(500);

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
        // `AppHandle::restart` never returns, and an MQTT `cmd/restart` is
        // handled on the thread that drives the broker connection: restarting
        // right here would end the process with the command's ack still in
        // the outgoing queue, so the sender never hears back.
        let app = self.app_handle.clone();
        let delayed = std::thread::Builder::new()
            .name("restart".into())
            .spawn(move || {
                std::thread::sleep(RESTART_DELAY);
                app.restart();
            });
        if delayed.is_err() {
            self.app_handle.restart();
        }
    }

    fn quit_launcher(&self) {
        let app = self.app_handle.clone();
        let delayed = std::thread::Builder::new()
            .name("quit".into())
            .spawn(move || {
                std::thread::sleep(RESTART_DELAY);
                app.exit(0);
            });
        if delayed.is_err() {
            self.app_handle.exit(0);
        }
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

/// Records every method invocation against itself - a test-only fake for
/// unit tests in this crate, letting them assert which side-effect was
/// selected without rebooting the test runner. Kept behind `#[cfg(test)]`
/// so it never reaches a production binary.
#[cfg(test)]
#[derive(Default)]
pub struct RecordingEffects {
    pub calls: std::sync::Mutex<Vec<&'static str>>,
}

#[cfg(test)]
impl RecordingEffects {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn snapshot(&self) -> Vec<&'static str> {
        self.calls.lock().unwrap().clone()
    }
}

#[cfg(test)]
impl ActionEffects for RecordingEffects {
    fn restart_launcher(&self) {
        self.calls.lock().unwrap().push("restart_launcher");
    }
    fn quit_launcher(&self) {
        self.calls.lock().unwrap().push("quit_launcher");
    }
    fn reboot_system(&self) {
        self.calls.lock().unwrap().push("reboot_system");
    }
    fn shutdown_system(&self) {
        self.calls.lock().unwrap().push("shutdown_system");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recording_effects_capture_every_variant() {
        let r = RecordingEffects::new();
        r.restart_launcher();
        r.reboot_system();
        r.shutdown_system();
        assert_eq!(
            r.snapshot(),
            vec!["restart_launcher", "reboot_system", "shutdown_system"]
        );
    }

    #[test]
    fn recording_effects_can_be_used_as_dyn_action_effects() {
        // The fake needs to behave like the production impl when passed by
        // dyn ref to `mqtt::dispatch_action`.
        let r: &dyn ActionEffects = &RecordingEffects::new();
        r.reboot_system();
        // No assertion - the test simply verifies the dyn-compat trait
        // signature compiles. The recording itself is exercised above.
    }
}
