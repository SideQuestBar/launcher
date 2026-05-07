// SPDX-License-Identifier: GPL-3.0-or-later
//! Game process lifecycle: spawn, monitor, pause/resume, stop.
//!
//! [`GameProcessManager`] is the single owner of "is a game running and what
//! is its state?". The launch routines themselves — one per
//! [`crate::types::Launcher`] variant — live in [`launchers`] so this file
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
    sync::{Arc, Mutex},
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
            game_started_at: Arc::new(Mutex::new(None)),
            playtime,
        }
    }

    pub fn stop(&self) -> Result<(), LauncherError> {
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
                .map_err(|e| LauncherError::Io(format!("Failed to stop game: {}", e)))?;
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
                    .args(["-9", &format!("-{}", pgid)])
                    .output();
            }
            return Ok(());
        }
        drop(lock);

        // Steam game (or wrapper-launched game whose direct child has
        // already exited): kill the reaper and its entire process tree.
        // Scanning /proc by PPid is reliable for live process trees.
        // For wrapper-launched games we additionally signal the pgrp so
        // orphans reparented to PID 1 still get reaped.
        if let Some(pid) = *self
            .watched_pid
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)?
        {
            log::info!("Killing game process tree rooted at pid={}", pid);
            kill_process_tree(pid);
            // `kill -9 -<pgid>` reaches every process still in that group,
            // including ones reparented to PID 1 after the leader exited.
            let _ = std::process::Command::new("kill")
                .args(["-9", &format!("-{}", pid)])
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
            let _ = std::process::Command::new("kill")
                .args(["-STOP", &pid])
                .output();
            *self
                .game_paused
                .lock()
                .map_err(|_| LauncherError::LockPoisoned)? = true;
            return Ok(());
        }
        drop(lock);

        if let Some(pid) = *self
            .watched_pid
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)?
        {
            let _ = std::process::Command::new("kill")
                .args(["-STOP", &pid.to_string()])
                .output();
            *self
                .game_paused
                .lock()
                .map_err(|_| LauncherError::LockPoisoned)? = true;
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
    log::debug!("kill -9 {}", root_pid);
}
