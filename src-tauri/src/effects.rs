// SPDX-License-Identifier: GPL-3.0-or-later
//! Side-effecting system actions (`restart`, `quit`, `reboot`, `shutdown`) behind a
//! trait so [`crate::mqtt::dispatch_action`] is testable without actually
//! restarting the Tauri runtime or shelling out to `systemctl`.
//!
//! Production wiring uses [`RealActionEffects`], which holds an
//! [`AppHandle`] and shells out for the system actions. Tests substitute a
//! `RecordingEffects { calls: Mutex<Vec<&'static str>> }` and assert which
//! variants were invoked.

use crate::game_process::GameProcessManager;
use crate::mqtt_state::SharedLauncherState;
use crate::util::wait_until;
use std::process::Command;
use std::time::Duration;
use tauri::{AppHandle, Manager};

/// The destructive actions an MQTT command can trigger. Kept narrow on
/// purpose: anything that already returns a `Result` and doesn't change the
/// world stays on `AppHandle` directly.
///
/// Each of them returns at once. What it does follows a moment later (see
/// [`RESTART_DELAY`]), after the running game and an open web page have been
/// closed.
pub trait ActionEffects: Send + Sync {
    /// Restart the launcher binary in-process (Tauri's
    /// [`AppHandle::restart`]).
    fn restart_launcher(&self);

    /// Close the launcher, leaving the desktop (maintenance on the machine).
    fn quit_launcher(&self);

    /// Ask `systemd` to reboot the machine.
    fn reboot_system(&self);

    /// Ask `systemd` to power off the machine.
    fn shutdown_system(&self);
}

/// How long a restart waits for what was just queued (the MQTT ack of the
/// command that asked for it) to go out.
const RESTART_DELAY: Duration = Duration::from_millis(500);

/// How long the running game and an open web page get to close before the
/// launcher goes anyway. A game that ignores the request is killed after 3 s.
pub const WIND_DOWN: Duration = Duration::from_secs(10);

/// Production impl: shells out to `systemctl` and calls
/// [`AppHandle::restart`] for the in-process restart.
pub struct RealActionEffects {
    app_handle: AppHandle,
}

impl RealActionEffects {
    pub fn new(app_handle: AppHandle) -> Self {
        Self { app_handle }
    }

    /// Runs `then` on a thread of its own, once nothing is left that it would
    /// cut off or leave behind.
    ///
    /// Never right away: an MQTT command is handled on the thread that drives
    /// the broker connection. Restarting there (`AppHandle::restart` never
    /// returns) would end the process with the command's ack still in the
    /// outgoing queue, so the sender never hears back.
    fn wind_down_then(&self, then: fn(&AppHandle)) {
        let app = self.app_handle.clone();
        let started = std::thread::Builder::new()
            .name("wind-down".into())
            .spawn(move || {
                std::thread::sleep(RESTART_DELAY);
                wind_down(&app);
                then(&app);
            });
        if started.is_err() {
            then(&self.app_handle);
        }
    }

    fn leave(&self, then: fn(&AppHandle)) {
        if let Some(state) = self.app_handle.try_state::<crate::AppState>() {
            state.game_process.refuse_launches();
        }
        self.wind_down_then(then);
    }
}

/// Asks for `verb` (reboot, poweroff). The launcher stays when the system
/// refuses, so games have to start again then.
fn systemctl(app: &AppHandle, verb: &str) {
    let refused = match Command::new("systemctl").arg(verb).status() {
        Ok(status) if status.success() => return,
        Ok(status) => status.to_string(),
        Err(e) => e.to_string(),
    };
    log::error!("systemctl {verb} failed: {refused}");
    if let Some(state) = app.try_state::<crate::AppState>() {
        state.game_process.accept_launches();
    }
}

impl ActionEffects for RealActionEffects {
    fn restart_launcher(&self) {
        self.leave(|app| app.restart());
    }

    fn quit_launcher(&self) {
        self.leave(|app| app.exit(0));
    }

    fn reboot_system(&self) {
        self.leave(|app| systemctl(app, "reboot"));
    }

    fn shutdown_system(&self) {
        self.leave(|app| systemctl(app, "poweroff"));
    }
}

/// Closes the running game and an open web page. The next launcher wouldn't
/// know of them: nobody could end them, the session would never be recorded,
/// and the game would go on saving into files that aren't its player's any
/// more.
fn wind_down(app: &AppHandle) {
    let Some(state) = app.try_state::<crate::AppState>() else {
        return;
    };
    let page = crate::browser::pid();
    crate::browser::close(app, &state.shared);
    let rest = || {
        let proc_src = crate::proc::LinuxProcSource;
        !state.saves.is_mounted()
            && !page.is_some_and(|pid| crate::proc::is_running(&proc_src, pid))
    };
    if !end_game(&state.shared, &state.game_process, rest, WIND_DOWN) {
        log::warn!("the running game or web page did not end in time - leaving it behind");
    }
}

/// Closes the running game (or the one being started) and waits until its
/// session has ended and `rest` holds, `timeout` at most; whether they did.
fn end_game(
    shared: &SharedLauncherState,
    game_process: &GameProcessManager,
    rest: impl Fn() -> bool,
    timeout: Duration,
) -> bool {
    if let Err(e) = crate::mqtt::close_game(shared, game_process) {
        log::warn!("cannot stop the running game: {e}");
    }
    wait_until(
        || !game_process.is_running_or_launching() && rest(),
        timeout,
    )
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
    use crate::types::LauncherError;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    fn station() -> (Arc<SharedLauncherState>, Arc<GameProcessManager>) {
        let (tx, _rx) = std::sync::mpsc::channel();
        let nowhere = std::env::temp_dir().join("sidelauncher-no-such-playtime.json");
        let playtime = Arc::new(crate::playtime::PlaytimeStore::load(nowhere));
        (
            SharedLauncherState::new(tx),
            Arc::new(GameProcessManager::new(playtime)),
        )
    }

    // `cmd/restart` left the game running behind the new launcher, which knew
    // nothing of it.
    #[test]
    fn the_launcher_waits_for_its_game_and_its_saves_before_it_ends() {
        let (shared, game_process) = station();
        *game_process.game_running.lock().unwrap() = true;
        let saves_away = Arc::new(AtomicBool::new(false));
        let watcher = {
            let (game_process, saves_away) = (Arc::clone(&game_process), Arc::clone(&saves_away));
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(200));
                *game_process.game_running.lock().unwrap() = false;
                std::thread::sleep(Duration::from_millis(200));
                saves_away.store(true, Ordering::SeqCst);
            })
        };
        let rest = || saves_away.load(Ordering::SeqCst);
        assert!(end_game(
            &shared,
            &game_process,
            rest,
            Duration::from_secs(5)
        ));
        let (running, away) = (game_process.is_running(), rest());
        watcher.join().unwrap();
        assert!(!running && away);
    }

    #[test]
    fn a_launcher_that_ends_calls_off_a_launch_and_starts_no_other() {
        let (shared, game_process) = station();
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let launch = {
            let game_process = Arc::clone(&game_process);
            std::thread::spawn(move || {
                game_process.launch_exclusive(
                    || {
                        entered_tx.send(()).unwrap();
                        std::thread::sleep(Duration::from_millis(200));
                        Ok(())
                    },
                    || panic!("started while the launcher ends"),
                    || {},
                )
            })
        };
        entered_rx.recv().unwrap();
        game_process.refuse_launches();
        assert!(end_game(
            &shared,
            &game_process,
            || true,
            Duration::from_secs(5)
        ));
        assert!(matches!(
            launch.join().unwrap(),
            Err(LauncherError::Cancelled)
        ));
        let next = game_process.launch_exclusive(|| Ok(()), || panic!("started"), || {});
        assert!(matches!(next, Err(LauncherError::Cancelled)));

        // The system refused to restart: the launcher goes on.
        game_process.accept_launches();
        let mut started = false;
        let again = game_process.launch_exclusive(
            || Ok(()),
            || {
                started = true;
                Ok(())
            },
            || {},
        );
        assert!(again.is_ok() && started);
    }

    #[test]
    fn a_game_that_does_not_end_cannot_hold_up_the_launcher_forever() {
        let (shared, game_process) = station();
        *game_process.game_running.lock().unwrap() = true;
        assert!(!end_game(
            &shared,
            &game_process,
            || true,
            Duration::from_millis(200)
        ));
    }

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
