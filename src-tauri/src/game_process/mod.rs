// SPDX-License-Identifier: GPL-3.0-or-later
//! Game process lifecycle: spawn, monitor, pause/resume, stop.
//!
//! [`GameProcessManager`] is the single owner of "is a game running and what
//! is its state?". The launch routines themselves - one per
//! [`crate::types::Launcher`] variant - live in [`launchers`] so this file
//! stays focused on the public surface (start/stop/pause/resume) and the
//! shared state struct fields each variant mutates.
//!
//! Cross-thread state model: every mutable field is wrapped in
//! `Arc<Mutex<...>>` so the watcher threads spawned per launch can update
//! it after the original `launch()` call has returned. The fields are
//! `pub(super)` so [`launchers`] can reach them; nothing outside this
//! module sees them directly.

mod launchers;

use crate::playtime::PlaytimeStore;
use crate::types::LauncherError;
use std::{
    process::Child,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Instant,
};

pub struct GameProcessManager {
    pub(super) current_process: Arc<Mutex<Option<Child>>>,
    pub game_running: Arc<Mutex<bool>>,
    /// True while the game has been explicitly paused (SIGSTOP) by the launcher.
    pub(super) game_paused: Arc<Mutex<bool>>,
    pub(super) current_game_id: Arc<Mutex<Option<String>>>,
    /// PID of an externally-monitored process (Steam reaper or PCSX2) rather than a direct child.
    pub(super) watched_pid: Arc<Mutex<Option<u32>>>,
    /// Steam app id of the currently launched game, if any. Set by the
    /// Steam launcher path so [`stop`] can do a comprehensive cmdline-based
    /// sweep even when discovery never managed to attach to the reaper -
    /// the orphan-process case the previous implementation could not
    /// recover from.
    pub(super) current_steam_app_id: Arc<Mutex<Option<u64>>>,
    /// Set by [`stop`] to tell long-running watcher threads to abort early.
    /// The Steam watcher's discovery loop polls this every iteration so a
    /// user clicking Stop during the 120 s discovery window doesn't have to
    /// wait it out.
    pub(super) stop_requested: Arc<AtomicBool>,
    /// Wall-clock instant the current game entered the Playing state. Cleared on stop.
    pub(super) game_started_at: Arc<Mutex<Option<Instant>>>,
    /// Persistent per-game playtime totals.
    pub(super) playtime: Arc<PlaytimeStore>,
}

impl GameProcessManager {
    pub fn new(playtime: Arc<PlaytimeStore>) -> Self {
        Self {
            current_process: Arc::new(Mutex::new(None)),
            game_running: Arc::new(Mutex::new(false)),
            game_paused: Arc::new(Mutex::new(false)),
            current_game_id: Arc::new(Mutex::new(None)),
            watched_pid: Arc::new(Mutex::new(None)),
            current_steam_app_id: Arc::new(Mutex::new(None)),
            stop_requested: Arc::new(AtomicBool::new(false)),
            game_started_at: Arc::new(Mutex::new(None)),
            playtime,
        }
    }

    pub fn stop(&self) -> Result<(), LauncherError> {
        // Tell any watcher thread that's mid-discovery to abort. The Steam
        // watcher polls this every ~500 ms; the others ignore it (they
        // already have a direct child to monitor and exit promptly on
        // SIGKILL of that child).
        self.stop_requested.store(true, Ordering::SeqCst);

        *self
            .game_paused
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)? = false;
        let mut lock = self
            .current_process
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)?;
        if let Some(child) = lock.as_mut() {
            child
                .kill()
                .map_err(|e| LauncherError::Io(format!("Failed to stop game: {e}")))?;
            log::info!("Game process killed");
            // Also try to take down the rest of the pgrp in case the
            // direct child was a wrapper that already forked the real
            // game. Best-effort: if no other group members exist, the
            // signal is a no-op.
            if let Some(pgid) = *self
                .watched_pid
                .lock()
                .map_err(|_| LauncherError::LockPoisoned)?
            {
                let _ = std::process::Command::new("kill")
                    .args(["-9", &format!("-{pgid}")])
                    .output();
            }
            return Ok(());
        }
        drop(lock);

        // Steam game: do a comprehensive cmdline-scoped sweep. This path
        // also runs when discovery never managed to attach a `watched_pid`,
        // so an orphan game can always be killed from the UI.
        if let Some(app_id) = *self
            .current_steam_app_id
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)?
        {
            kill_steam_app(app_id);
            // kill_steam_app already swept descendants + pgrps for every
            // AppId=<id> root. Returning here avoids the fall-through
            // sending `kill -9 -<pid>` against a stale (and possibly
            // recycled) pgid via the `watched_pid` path below.
            return Ok(());
        }

        // Non-Steam, wrapper-launched fallback: reaper / emulator process
        // tree we discovered via /proc scanning. Scanning by PPid is
        // reliable for live process trees; we also signal the pgrp so
        // orphans reparented to PID 1 still get reaped.
        if let Some(pid) = *self
            .watched_pid
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)?
        {
            log::info!("Killing game process tree rooted at pid={pid}");
            kill_process_tree(pid);
            let _ = std::process::Command::new("kill")
                .args(["-9", &format!("-{pid}")])
                .output();
        }
        Ok(())
    }

    pub fn is_running(&self) -> bool {
        self.game_running.lock().map(|g| *g).unwrap_or(false)
    }

    pub fn is_paused(&self) -> bool {
        self.game_paused.lock().map(|p| *p).unwrap_or(false)
    }

    pub fn current_game_id_snapshot(&self) -> Option<String> {
        self.current_game_id.lock().ok().and_then(|g| g.clone())
    }

    /// Sends SIGSTOP to freeze the running game.
    /// For Steam games, stops the reaper (best-effort; the reaper may not propagate to child games).
    pub fn pause(&self) -> Result<(), LauncherError> {
        let lock = self
            .current_process
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)?;
        if let Some(child) = lock.as_ref() {
            let pid = child.id().to_string();
            // Only flip `game_paused` if the signal actually landed -
            // otherwise the menu thinks the game is paused while it keeps
            // running underneath it, which desyncs resume() too.
            if signal_succeeded("-STOP", &pid) {
                *self
                    .game_paused
                    .lock()
                    .map_err(|_| LauncherError::LockPoisoned)? = true;
            }
            return Ok(());
        }
        drop(lock);

        if let Some(pid) = *self
            .watched_pid
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)?
        {
            if signal_succeeded("-STOP", &pid.to_string()) {
                *self
                    .game_paused
                    .lock()
                    .map_err(|_| LauncherError::LockPoisoned)? = true;
            }
        }
        Ok(())
    }

    /// Sends SIGCONT to resume the game and raises its window.
    pub fn resume(&self) -> Result<(), LauncherError> {
        *self
            .game_paused
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)? = false;
        let lock = self
            .current_process
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)?;
        if let Some(child) = lock.as_ref() {
            let game_pid = child.id();
            log::info!("resume: sending SIGCONT to direct process pid={}", game_pid);
            let _ = std::process::Command::new("kill")
                .args(["-CONT", &game_pid.to_string()])
                .output();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(150));
                log::info!("resume: calling focus_process({})", game_pid);
                crate::window_utils::focus_process(game_pid);
            });
            return Ok(());
        }
        drop(lock);

        if let Some(pid) = *self
            .watched_pid
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)?
        {
            log::info!("resume: sending SIGCONT to steam reaper pid={}", pid);
            let _ = std::process::Command::new("kill")
                .args(["-CONT", &pid.to_string()])
                .output();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(150));
                log::info!("resume: calling focus_process({})", pid);
                crate::window_utils::focus_process(pid);
            });
        }
        Ok(())
    }
}

/// Runs `kill <signal> <target>` and reports whether the signal landed.
/// Used by [`GameProcessManager::pause`] to gate `game_paused = true` on
/// the actual SIGSTOP outcome - a dead or permission-denied target then
/// leaves `game_paused` consistent with reality. `resume` deliberately
/// flips the flag first (the user's intent is to be unpaused) regardless
/// of whether SIGCONT lands, so it does not use this helper.
fn signal_succeeded(signal: &str, target: &str) -> bool {
    std::process::Command::new("kill")
        .args([signal, target])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Recursively kills a process and all of its descendants via PPid scanning.
///
/// Defined at module level so [`launchers`] can fall through to it for the
/// Steam reaper's process tree. The actual `/proc` walk lives in
/// [`crate::proc::find_children`].
pub(super) fn kill_process_tree(root_pid: u32) {
    for child in crate::proc::find_children(&crate::proc::LinuxProcSource, root_pid) {
        kill_process_tree(child);
    }
    let _ = std::process::Command::new("kill")
        .args(["-9", &root_pid.to_string()])
        .output();
    log::debug!("kill -9 {root_pid}");
}

/// Kills every Steam helper / reaper process associated with `app_id` plus
/// all of their descendants and process groups. Uses two passes (SIGTERM →
/// SIGKILL) so well-behaved processes (most Steam Linux Runtime helpers)
/// can flush state cleanly while runaways still get force-killed.
///
/// The cmdline needle is NUL-terminated (`AppId=480\0`) so partial-prefix
/// collisions (e.g. `AppId=4801`) don't return spurious matches.
pub(super) fn kill_steam_app(app_id: u64) {
    let needle = format!("AppId={app_id}\0");
    let src = crate::proc::LinuxProcSource;
    let roots = crate::proc::find_processes_by_cmdline(&src, &needle);

    if roots.is_empty() {
        log::info!("kill_steam_app: no processes matching AppId={app_id} found");
        return;
    }

    // Snapshot every PID we want gone - root + descendants - before sending
    // any signal. A process that forks during SIGTERM otherwise escapes
    // SIGKILL.
    let mut all_pids: Vec<u32> = Vec::new();
    for root in &roots {
        for pid in crate::proc::all_descendants(&src, *root) {
            if !all_pids.contains(&pid) {
                all_pids.push(pid);
            }
        }
    }

    log::info!(
        "kill_steam_app: AppId={} → {} root(s), {} total pid(s) to terminate",
        app_id,
        roots.len(),
        all_pids.len()
    );

    for pid in &all_pids {
        let _ = std::process::Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .output();
    }
    // Also TERM each pgrp so anything reparented to PID 1 gets caught.
    // The process_exists check shrinks the PID-recycle race window: a
    // recycled root PID could put us in a brand-new unrelated pgrp,
    // which we'd then signal. The check isn't airtight (TOCTOU between
    // exists() and the fork+exec of `kill`), but it cuts the most likely
    // failure mode (PID gone for several seconds before SIGTERM hits).
    for root in &roots {
        if crate::proc::process_exists(&src, *root) {
            let _ = std::process::Command::new("kill")
                .args(["-TERM", &format!("-{root}")])
                .output();
        }
    }

    std::thread::sleep(std::time::Duration::from_secs(3));

    for pid in &all_pids {
        if crate::proc::process_exists(&src, *pid) {
            let _ = std::process::Command::new("kill")
                .args(["-9", &pid.to_string()])
                .output();
        }
    }
    // Same recycle-guard for the per-pgrp SIGKILL: only signal the group if
    // its leader is still alive. Otherwise the PID may have been recycled
    // into an unrelated pgrp that we'd nuke.
    for root in &roots {
        if crate::proc::process_exists(&src, *root) {
            let _ = std::process::Command::new("kill")
                .args(["-9", &format!("-{root}")])
                .output();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::playtime::PlaytimeStore;
    use std::sync::Arc;

    fn dummy_manager() -> GameProcessManager {
        // PlaytimeStore points at a non-existent path - `load` is permissive
        // and just yields an empty store, which is what we want for tests
        // that never call `add`.
        let pt = Arc::new(PlaytimeStore::load(
            std::env::temp_dir().join(format!("__test_pt_{}.json", std::process::id())),
        ));
        GameProcessManager::new(pt)
    }

    #[test]
    fn fresh_manager_reports_not_running_not_paused() {
        let m = dummy_manager();
        assert!(!m.is_running());
        assert!(!m.is_paused());
        assert_eq!(m.current_game_id_snapshot(), None);
    }

    #[test]
    fn signal_succeeded_returns_false_for_unknown_pid() {
        // UNIT-R-13a: signal_succeeded must return false for non-existent
        // PIDs. PID 0xFFFFFFFE is reserved / never assigned.
        assert!(!signal_succeeded("-0", "4294967294"));
    }

    #[test]
    fn kill_process_tree_against_nonexistent_root_is_noop() {
        // We can't observe the side effect of `kill -9 <unknown>` directly,
        // but we can confirm the function returns cleanly without panic
        // when handed a PID that has no /proc entry.
        kill_process_tree(4294967294);
    }
}
