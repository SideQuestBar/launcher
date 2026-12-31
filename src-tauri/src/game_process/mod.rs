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
use crate::types::{LaunchOption, LauncherError};
use crate::util::lock_or_recover;
use std::{
    process::Child,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Instant,
};

/// Everything a launch was asked with, enough to start the game again the
/// same way ([`GameProcessManager::restart`]).
#[derive(Debug, Clone)]
pub struct LaunchRequest {
    pub game_id: String,
    /// 0-based; the first option when `None`.
    pub option: Option<usize>,
    /// The option itself, not looked up again for a restart: the library may
    /// have been reloaded while the game was running.
    pub launch_option: LaunchOption,
    pub asked_at: Instant,
}

/// The launch of the running game.
#[derive(Debug)]
pub(super) struct SessionLaunch {
    pub(super) request: LaunchRequest,
    /// Closed to be started again. Under the same lock as the launch, which
    /// the end of the session takes: a restart asked for just as the game
    /// quits by itself can't be left behind for the next game.
    pub(super) restart: bool,
}

pub struct GameProcessManager {
    pub(super) current_process: Arc<Mutex<Option<Child>>>,
    pub game_running: Arc<Mutex<bool>>,
    /// True while the game has been explicitly paused (SIGSTOP) by the launcher.
    pub(super) game_paused: Arc<Mutex<bool>>,
    pub(super) current_game_id: Arc<Mutex<Option<String>>>,
    /// PID of an externally-monitored process (Steam reaper or PCSX2) rather than a direct child.
    pub(super) watched_pid: Arc<Mutex<Option<u32>>>,
    /// Process group of a game spawned by `spawn_and_monitor` (the child is
    /// made its own group leader). When set, pause/resume signal the whole
    /// group - SIGSTOP on just the direct child would freeze a wrapper
    /// script while the real game keeps running underneath the menu. None
    /// for Steam (reaper PID) and iso-scan (emulator PID) launches.
    pub(super) process_group: Arc<Mutex<Option<u32>>>,
    /// Steam app id of the currently launched game, if any. Set by the
    /// Steam launcher path so [`stop`] can do a comprehensive cmdline-based
    /// sweep even when discovery never managed to attach to the reaper -
    /// the orphan-process case the previous implementation could not
    /// recover from.
    pub(super) current_steam_app_id: Arc<Mutex<Option<u64>>>,
    /// The processes [`stop`] told to end, of a Steam game. The game itself is
    /// among them but can't be found again once Steam's wrappers around it
    /// are gone.
    pub(super) stopping: Arc<Mutex<Vec<u32>>>,
    /// The `NAME=value` environment entry of the running executable / Proton
    /// launch (see [`game_tag_entry`]). [`stop`] kills every process started
    /// with it: Wine double-forks and `setsid`s wineserver and the Windows
    /// game itself, so they are in neither the game's process group nor its
    /// process tree, and quitting used to leave them running behind the menu.
    pub(super) game_tag: Arc<Mutex<Option<String>>>,
    /// Set by [`stop`] to tell long-running watcher threads to abort early.
    /// The Steam and iso-scan discovery loops (both unbounded) poll this
    /// every iteration, so a user cancelling a launch is honoured within
    /// one 500 ms poll interval.
    pub(super) stop_requested: Arc<AtomicBool>,
    /// Wall-clock instant the current game entered the Playing state. Cleared on stop.
    pub(super) game_started_at: Arc<Mutex<Option<Instant>>>,
    /// Seconds of the *current* session already written to [`Self::playtime`]
    /// by a periodic checkpoint. The session-end write subtracts this so a
    /// checkpointed session isn't counted twice. Reset to 0 when a session
    /// ends.
    pub(super) session_credited_secs: Arc<Mutex<u64>>,
    /// Persistent per-game playtime totals.
    pub(super) playtime: Arc<PlaytimeStore>,
    /// How the running game was started. `None` when no game is running.
    pub(super) session_launch: Arc<Mutex<Option<SessionLaunch>>>,
    /// Set from the end of a session that is being restarted until the game
    /// is up again (or failed to start): no other launch and no package
    /// change gets in between.
    pub(super) restarting: Arc<AtomicBool>,
    /// The launcher itself is about to end, see [`Self::refuse_launches`].
    leaving: AtomicBool,
    /// Held for a whole launch, see [`Self::launch_exclusive`].
    launch_lock: Mutex<()>,
    /// Held while game packages change on disk ([`Self::while_idle`]); a
    /// launch waits for it, so it never starts from a half-swapped package.
    packages_lock: Mutex<()>,
}

impl GameProcessManager {
    pub fn new(playtime: Arc<PlaytimeStore>) -> Self {
        Self {
            current_process: Arc::new(Mutex::new(None)),
            game_running: Arc::new(Mutex::new(false)),
            game_paused: Arc::new(Mutex::new(false)),
            current_game_id: Arc::new(Mutex::new(None)),
            watched_pid: Arc::new(Mutex::new(None)),
            process_group: Arc::new(Mutex::new(None)),
            current_steam_app_id: Arc::new(Mutex::new(None)),
            stopping: Arc::new(Mutex::new(Vec::new())),
            game_tag: Arc::new(Mutex::new(None)),
            stop_requested: Arc::new(AtomicBool::new(false)),
            game_started_at: Arc::new(Mutex::new(None)),
            session_credited_secs: Arc::new(Mutex::new(0)),
            playtime,
            session_launch: Arc::new(Mutex::new(None)),
            restarting: Arc::new(AtomicBool::new(false)),
            leaving: AtomicBool::new(false),
            launch_lock: Mutex::new(()),
            packages_lock: Mutex::new(()),
        }
    }

    /// Runs `f` while no game is running or being launched, holding off any
    /// launch until it returns. `None`, without running `f`, when a game is
    /// running or a launch is under way.
    pub fn while_idle<T>(&self, f: impl FnOnce() -> T) -> Option<T> {
        let _packages = lock_or_recover(&self.packages_lock);
        match self.launch_lock.try_lock() {
            Ok(_) | Err(std::sync::TryLockError::Poisoned(_)) => {}
            Err(std::sync::TryLockError::WouldBlock) => return None,
        }
        if self.is_running() || self.is_restarting() {
            return None;
        }
        Some(f())
    }

    /// Runs a whole launch as one step: the running check, `prepare`
    /// (pointing the emulator at the right memory cards), `launch` (the
    /// spawn) and, when either fails, `failed` (undoing `prepare`). A launch
    /// asked for meanwhile - the screen and MQTT at once - is refused rather
    /// than interleaved: it would re-point the card folder under this one,
    /// and its cleanup would tear down this launch's cards.
    pub fn launch_exclusive(
        &self,
        prepare: impl FnOnce() -> Result<(), LauncherError>,
        launch: impl FnOnce() -> Result<(), LauncherError>,
        failed: impl FnOnce(),
    ) -> Result<(), LauncherError> {
        if self.is_restarting() {
            return Err(LauncherError::AlreadyRunning);
        }
        self.launch_locked(prepare, launch, failed)
    }

    /// [`Self::launch_exclusive`] for the game being restarted, the one
    /// launch let through meanwhile. The restart is over when it returns.
    pub fn relaunch_exclusive(
        &self,
        prepare: impl FnOnce() -> Result<(), LauncherError>,
        launch: impl FnOnce() -> Result<(), LauncherError>,
        failed: impl FnOnce(),
    ) -> Result<(), LauncherError> {
        let result = self.launch_locked(prepare, launch, failed);
        self.restarting.store(false, Ordering::SeqCst);
        result
    }

    fn launch_locked(
        &self,
        prepare: impl FnOnce() -> Result<(), LauncherError>,
        launch: impl FnOnce() -> Result<(), LauncherError>,
        failed: impl FnOnce(),
    ) -> Result<(), LauncherError> {
        let _guard = match self.launch_lock.try_lock() {
            Ok(g) => g,
            Err(std::sync::TryLockError::Poisoned(p)) => p.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return Err(LauncherError::AlreadyRunning),
        };
        if self.is_running() {
            return Err(LauncherError::AlreadyRunning);
        }
        // Kept for a game that is being restarted: a stop since it was closed
        // calls that off.
        if !self.is_restarting() {
            self.clear_stale_stop_request();
        }
        drop(lock_or_recover(&self.packages_lock));
        let result = self
            .unless_stopped()
            .and_then(|()| prepare())
            .and_then(|()| self.unless_stopped())
            .and_then(|()| launch());
        match &result {
            Err(_) => failed(),
            // The stop came while the process was being started, when there
            // was nothing to close yet.
            Ok(()) if self.unless_stopped().is_err() => {
                if let Err(e) = self.kill_game() {
                    log::warn!("closing a game stopped while it started: {e}");
                }
            }
            Ok(()) => {}
        }
        result
    }

    /// From here on no game starts: the launcher is about to end, and the game
    /// would run on out of its reach.
    pub fn refuse_launches(&self) {
        self.leaving.store(true, Ordering::SeqCst);
    }

    /// The launcher stays after all.
    pub fn accept_launches(&self) {
        self.leaving.store(false, Ordering::SeqCst);
    }

    fn unless_stopped(&self) -> Result<(), LauncherError> {
        if self.stop_requested.load(Ordering::SeqCst) || self.leaving.load(Ordering::SeqCst) {
            return Err(LauncherError::Cancelled);
        }
        Ok(())
    }

    /// Closes the running game to start it again the way it was started: the
    /// thread watching it does that once the session has ended, its saves and
    /// memory cards included. An error for a game whose launch option isn't
    /// `restartable`.
    pub fn restart(&self) -> Result<(), LauncherError> {
        let mut launch = lock_or_recover(&self.session_launch);
        let Some(launch) = launch
            .as_mut()
            .filter(|l| l.request.launch_option.restartable)
        else {
            return Err(LauncherError::Other(
                "the running game can't be restarted".into(),
            ));
        };
        launch.restart = true;
        // With the lock held: were the game to quit by itself just now, its
        // session would end first, and this stop call the restart off.
        self.kill_game().inspect_err(|_| launch.restart = false)
    }

    fn cancel_restart(&self) {
        if let Some(l) = lock_or_recover(&self.session_launch).as_mut() {
            l.restart = false;
        }
    }

    /// Closes the running game for good, also when it was being closed for a
    /// restart. A game that is still being started doesn't start.
    pub fn stop(&self) -> Result<(), LauncherError> {
        self.cancel_restart();
        self.kill_game()
    }

    fn kill_game(&self) -> Result<(), LauncherError> {
        // Tell watcher threads to abort early: the Steam watcher polls this
        // every ~500 ms during discovery, and the executable/Proton
        // watcher's pgrp-drain loop checks it each second. A launch under way
        // is called off by it. Cleared again at the start of the next launch
        // (see `clear_stale_stop_request`).
        self.stop_requested.store(true, Ordering::SeqCst);

        if let Some(tag) = self
            .game_tag
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)?
            .clone()
        {
            kill_tagged_processes(&tag);
        }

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
                let _ = crate::util::signal_pgid(pgid, libc::SIGKILL);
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
            let pids = kill_steam_app(app_id);
            lock_or_recover(&self.stopping).extend(pids);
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
            let _ = crate::util::signal_pgid(pid, libc::SIGKILL);
        }
        Ok(())
    }

    /// Clears a leftover stop request before a new launch. [`stop`] sets the
    /// flag unconditionally - including when nothing is running - and not
    /// every watcher tail resets it, so without this a stale `true` would
    /// make the next executable/Proton launch SIGKILL its own process group
    /// as soon as the direct (wrapper) child exits.
    pub(super) fn clear_stale_stop_request(&self) {
        self.stop_requested.store(false, Ordering::SeqCst);
        lock_or_recover(&self.stopping).clear();
    }

    pub fn is_running(&self) -> bool {
        self.game_running.lock().map(|g| *g).unwrap_or(false)
    }

    /// Between the two sessions of a restarted game.
    pub fn is_restarting(&self) -> bool {
        self.restarting.load(Ordering::SeqCst)
    }

    /// A game is running or a launch is under way (its saves and memory
    /// cards are being prepared, the process is being started).
    pub fn is_running_or_launching(&self) -> bool {
        matches!(
            self.launch_lock.try_lock(),
            Err(std::sync::TryLockError::WouldBlock)
        ) || self.is_running()
            || self.is_restarting()
    }

    /// When the running game was asked for.
    pub fn asked_at(&self) -> Option<Instant> {
        lock_or_recover(&self.session_launch)
            .as_ref()
            .map(|l| l.request.asked_at)
    }

    /// A game Steam was told to start: it has no process yet.
    #[cfg(test)]
    pub fn pretend_launched(&self, game_id: &str, asked_at: Instant) {
        let launcher = crate::types::Launcher::Steam {
            app_id: 1,
            args: vec![],
        };
        let mut game = crate::types::sample_game(game_id, vec![launcher]);
        *lock_or_recover(&self.game_running) = true;
        *lock_or_recover(&self.current_game_id) = Some(game_id.into());
        *lock_or_recover(&self.session_launch) = Some(SessionLaunch {
            request: LaunchRequest {
                game_id: game_id.into(),
                option: None,
                launch_option: game.launch_options.remove(0),
                asked_at,
            },
            restart: false,
        });
    }

    #[cfg(test)]
    pub fn pretend_process(&self, pgid: u32) {
        *lock_or_recover(&self.process_group) = Some(pgid);
    }

    /// Whether a game is up and taking input, not frozen behind the launcher.
    pub fn in_play(&self) -> bool {
        self.is_running()
            && !self.is_paused()
            && (lock_or_recover(&self.process_group).is_some()
                || lock_or_recover(&self.watched_pid).is_some())
    }

    pub fn is_paused(&self) -> bool {
        self.game_paused.lock().map(|p| *p).unwrap_or(false)
    }

    pub fn current_game_id_snapshot(&self) -> Option<String> {
        self.current_game_id.lock().ok().and_then(|g| g.clone())
    }

    /// The running game and how long it has been up. A Steam game counts
    /// from the moment Steam actually started it (0 until then).
    pub fn running_game(&self) -> Option<(String, u64)> {
        if !self.is_running() {
            return None;
        }
        let id = self.current_game_id_snapshot()?;
        let secs = self
            .game_started_at
            .lock()
            .ok()
            .and_then(|s| s.map(|i| i.elapsed().as_secs()))
            .unwrap_or(0);
        Some((id, secs))
    }

    /// Sends SIGSTOP to freeze the running game. Signals the whole process
    /// group when we own one (executable/Proton launches) so wrapper-script
    /// games freeze the actual game, not just the wrapper, and what Wine moved
    /// out of that group. For Steam games, Steam's wrappers and everything they
    /// started.
    pub fn pause(&self) -> Result<(), LauncherError> {
        // A game that is being closed has to run on for its last save.
        if self.stop_requested.load(Ordering::SeqCst) {
            return Ok(());
        }
        if let Some(pgid) = *self
            .process_group
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)?
        {
            // Only flip `game_paused` if the signal actually landed -
            // otherwise the menu thinks the game is paused while it keeps
            // running underneath it, which desyncs resume() too.
            let group = signal_group_succeeded(pgid, libc::SIGSTOP);
            let tagged = lock_or_recover(&self.game_tag).clone();
            if tagged.is_some_and(|tag| freeze(|| tagged_processes(&tag))) || group {
                *self
                    .game_paused
                    .lock()
                    .map_err(|_| LauncherError::LockPoisoned)? = true;
            }
            return Ok(());
        }

        let lock = self
            .current_process
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)?;
        if let Some(child) = lock.as_ref() {
            let pid = child.id();
            if signal_succeeded(pid, libc::SIGSTOP) {
                *self
                    .game_paused
                    .lock()
                    .map_err(|_| LauncherError::LockPoisoned)? = true;
            }
            return Ok(());
        }
        drop(lock);

        if let Some(app_id) = *lock_or_recover(&self.current_steam_app_id) {
            if freeze(|| steam_processes(&steam_wrappers(app_id))) {
                *lock_or_recover(&self.game_paused) = true;
            }
            return Ok(());
        }

        if let Some(pid) = *self
            .watched_pid
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)?
        {
            if signal_succeeded(pid, libc::SIGSTOP) {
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
        if let Some(pid) = self.unfreeze()? {
            focus_after_resume(pid, lock_or_recover(&self.game_tag).clone());
        }
        Ok(())
    }

    /// The signals of [`Self::resume`], mirroring [`Self::pause`]: whole
    /// process group when we own one, single PID otherwise. Returns the
    /// process to look for the game's window from. Deliberately flips
    /// `game_paused` first (the user's intent is to be unpaused) regardless of
    /// whether the signal lands.
    fn unfreeze(&self) -> Result<Option<u32>, LauncherError> {
        *self
            .game_paused
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)? = false;

        if let Some(pgid) = *self
            .process_group
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)?
        {
            log::info!("resume: sending SIGCONT to process group {pgid}");
            let _ = crate::util::signal_pgid(pgid, libc::SIGCONT);
            if let Some(tag) = lock_or_recover(&self.game_tag).as_deref() {
                for pid in tagged_processes(tag) {
                    let _ = crate::util::signal_pid(pid, libc::SIGCONT);
                }
            }
            // The group leader is the direct child (`process_group(0)`), so
            // its PID doubles as the window-focus target.
            return Ok(Some(pgid));
        }

        let lock = self
            .current_process
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)?;
        if let Some(child) = lock.as_ref() {
            let game_pid = child.id();
            log::info!("resume: sending SIGCONT to direct process pid={}", game_pid);
            let _ = crate::util::signal_pid(game_pid, libc::SIGCONT);
            return Ok(Some(game_pid));
        }
        drop(lock);

        let watched = *self
            .watched_pid
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)?;
        if let Some(app_id) = *lock_or_recover(&self.current_steam_app_id) {
            let pids = steam_processes(&steam_wrappers(app_id));
            log::info!("resume: sending SIGCONT to the Steam game: {pids:?}");
            for pid in pids {
                let _ = crate::util::signal_pid(pid, libc::SIGCONT);
            }
        } else if let Some(pid) = watched {
            log::info!("resume: sending SIGCONT to watched pid={}", pid);
            let _ = crate::util::signal_pid(pid, libc::SIGCONT);
        }
        Ok(watched)
    }
}

/// Re-focus the game window shortly after SIGCONT. The 150 ms delay gives
/// the compositor a beat to map the window again before we ask for focus.
/// `tag`: the launch tag, as the window of a Windows game belongs to a process
/// that left the tree of `pid`.
fn focus_after_resume(pid: u32, tag: Option<String>) {
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(150));
        log::info!("resume: calling focus_process({})", pid);
        let tagged = tag.map(|tag| tagged_processes(&tag)).unwrap_or_default();
        crate::window_utils::focus_process(pid, &tagged);
    });
}

/// Sends `sig` to `pid` and reports whether it landed. Used by
/// [`GameProcessManager::pause`] to gate `game_paused = true` on the actual
/// SIGSTOP outcome - a dead (ESRCH) or permission-denied (EPERM) target then
/// leaves `game_paused` consistent with reality. `resume` deliberately flips
/// the flag first (the user's intent is to be unpaused) regardless of
/// whether SIGCONT lands, so it does not use this helper.
fn signal_succeeded(pid: u32, sig: i32) -> bool {
    match crate::util::signal_pid(pid, sig) {
        Ok(()) => true,
        Err(e) => {
            log::warn!("signal {sig} to pid {pid} failed: {e}");
            false
        }
    }
}

/// Group variant of [`signal_succeeded`].
fn signal_group_succeeded(pgid: u32, sig: i32) -> bool {
    match crate::util::signal_pgid(pgid, sig) {
        Ok(()) => true,
        Err(e) => {
            log::warn!("signal {sig} to pgid {pgid} failed: {e}");
            false
        }
    }
}

/// Kills a process and all of its descendants.
///
/// Takes a single [`crate::proc::all_descendants`] snapshot and signals the
/// root before its children, the same rigor [`kill_steam_app`] documents. The
/// previous implementation re-scanned `/proc` at every level and killed
/// children bottom-up, which left the still-alive parent free to fork a
/// replacement into a level the walk had already passed.
///
/// Defined at module level so [`launchers`] can fall through to it for the
/// Steam reaper's process tree.
pub(super) fn kill_process_tree(root_pid: u32) {
    // `all_descendants` returns the root at index 0, so the forker dies first.
    let pids = crate::proc::all_descendants(&crate::proc::LinuxProcSource, root_pid);
    for pid in &pids {
        let _ = crate::util::signal_pid(*pid, libc::SIGKILL);
    }
    log::debug!("SIGKILL process tree rooted at {root_pid}: {pids:?}");
}

/// Environment variable carrying a launch's tag, inherited by everything the
/// game starts.
const GAME_TAG_VAR: &str = "SIDELAUNCHER_GAME";

/// Grace period between SIGTERM and SIGKILL when stopping a game. wineserver
/// writes the prefix's registry (where many Windows games keep their
/// settings) on SIGTERM; a SIGKILL right away would lose it.
const STOP_GRACE: std::time::Duration = std::time::Duration::from_secs(3);

/// A fresh `NAME=value` environment entry identifying one launch.
pub(super) fn game_tag_entry() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    format!("{GAME_TAG_VAR}={}-{nanos}", std::process::id())
}

/// Every process started with the environment entry `tag`.
fn tagged_processes(tag: &str) -> Vec<u32> {
    crate::proc::find_processes_by_environ(&crate::proc::LinuxProcSource, tag)
}

/// SIGSTOPs every process of the game that `find` finds; whether there was one.
fn freeze(find: impl Fn() -> Vec<u32>) -> bool {
    let stop = |pid| signal_succeeded(pid, libc::SIGSTOP);
    freeze_all(find, stop, crate::proc::stands_still)
}

fn freeze_all(
    find: impl Fn() -> Vec<u32>,
    stop: impl Fn(u32) -> bool,
    stands_still: impl Fn(u32) -> bool,
) -> bool {
    let mut frozen = Vec::new();
    // A few rounds: a process can fork between a scan and its SIGSTOP. It also
    // finishes the fork it is in the middle of, so the next scan waits until it
    // stands still.
    for _ in 0..5 {
        let mut new = find();
        new.retain(|pid| !frozen.contains(pid) && stop(*pid));
        if new.is_empty() {
            break;
        }
        let deadline = Instant::now() + std::time::Duration::from_millis(50);
        while !new.iter().all(|pid| stands_still(*pid)) && Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        frozen.extend(new);
    }
    !frozen.is_empty()
}

/// SIGTERMs every process started with the environment entry `tag`, then,
/// after [`STOP_GRACE`] on a spawned thread, SIGKILLs whatever still carries
/// it. Processes are found by a fresh `/proc` scan each time, so nothing a
/// recycled PID points at is signalled. Returns without waiting, like
/// [`kill_steam_app`].
pub(super) fn kill_tagged_processes(tag: &str) {
    let pids = tagged_processes(tag);
    if pids.is_empty() {
        return;
    }
    log::info!("Stopping {} process(es) of the game: {pids:?}", pids.len());
    for pid in &pids {
        let _ = crate::util::signal_pid(*pid, libc::SIGTERM);
        // A game closed from the menu is frozen: it couldn't act on it.
        let _ = crate::util::signal_pid(*pid, libc::SIGCONT);
    }
    let tag = tag.to_string();
    std::thread::spawn(move || {
        std::thread::sleep(STOP_GRACE);
        // A few rounds: a process can fork between a scan and its SIGKILL.
        for _ in 0..5 {
            let left = tagged_processes(&tag);
            if left.is_empty() {
                return;
            }
            log::info!(
                "SIGKILL {} game process(es) left after SIGTERM: {left:?}",
                left.len()
            );
            for pid in &left {
                let _ = crate::util::signal_pid(*pid, libc::SIGKILL);
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    });
}

/// Steam's wrappers around the game `app_id`, which carry its id in their
/// arguments.
fn steam_wrappers(app_id: u64) -> Vec<u32> {
    let needle = format!("AppId={app_id}\0");
    crate::proc::find_processes_by_cmdline(&crate::proc::LinuxProcSource, &needle)
}

/// `wrappers` and everything they started, the game itself among it.
fn steam_processes(wrappers: &[u32]) -> Vec<u32> {
    let mut all: Vec<u32> = Vec::new();
    for root in wrappers {
        for pid in crate::proc::all_descendants(&crate::proc::LinuxProcSource, *root) {
            if !all.contains(&pid) {
                all.push(pid);
            }
        }
    }
    all
}

/// Kills every Steam helper / reaper process associated with `app_id` plus
/// all of their descendants and process groups. Uses two passes (SIGTERM →
/// SIGKILL) so well-behaved processes (most Steam Linux Runtime helpers)
/// can flush state cleanly while runaways still get force-killed.
///
/// Returns after the SIGTERM pass; the SIGKILL escalation runs on a spawned
/// thread 3 s later. Callers include async Tauri commands and the MQTT
/// network thread, neither of which can afford to block for the grace
/// period - and "the game is gone" is signalled by the Steam watcher's
/// `game_stopped` event, not by this function returning. Best-effort by
/// design: if the launcher exits within the grace period the escalation
/// never runs, same as any other kill the launcher didn't live to finish.
///
/// The cmdline needle is NUL-terminated (`AppId=480\0`) so partial-prefix
/// collisions (e.g. `AppId=4801`) don't return spurious matches.
///
/// Returns the processes it told to end.
pub fn kill_steam_app(app_id: u64) -> Vec<u32> {
    let src = crate::proc::LinuxProcSource;
    let roots = steam_wrappers(app_id);

    if roots.is_empty() {
        log::info!("kill_steam_app: no processes matching AppId={app_id} found");
        return Vec::new();
    }

    // Snapshot every PID we want gone - root + descendants - before sending
    // any signal. A process that forks during SIGTERM otherwise escapes
    // SIGKILL.
    let all_pids = steam_processes(&roots);

    log::info!(
        "kill_steam_app: AppId={} → {} root(s), {} total pid(s) to terminate",
        app_id,
        roots.len(),
        all_pids.len()
    );

    // SIGCONT: a game closed from the menu is frozen and couldn't act on it.
    for pid in &all_pids {
        let _ = crate::util::signal_pid(*pid, libc::SIGTERM);
        let _ = crate::util::signal_pid(*pid, libc::SIGCONT);
    }
    // Also TERM each pgrp so anything reparented to PID 1 gets caught.
    // The process_exists check shrinks the PID-recycle race window: a
    // recycled root PID could put us in a brand-new unrelated pgrp,
    // which we'd then signal. The check isn't airtight (TOCTOU between
    // exists() and kill(2)), but it cuts the most likely failure mode
    // (PID gone for several seconds before SIGTERM hits).
    for root in &roots {
        if crate::proc::process_exists(&src, *root) {
            let _ = crate::util::signal_pgid(*root, libc::SIGTERM);
            let _ = crate::util::signal_pgid(*root, libc::SIGCONT);
        }
    }

    let stopping = all_pids.clone();
    std::thread::spawn(move || {
        let src = crate::proc::LinuxProcSource;
        std::thread::sleep(std::time::Duration::from_secs(3));

        for pid in &all_pids {
            if crate::proc::process_exists(&src, *pid) {
                let _ = crate::util::signal_pid(*pid, libc::SIGKILL);
            }
        }
        // Same recycle-guard for the per-pgrp SIGKILL: only signal the group
        // if its leader is still alive. Otherwise the PID may have been
        // recycled into an unrelated pgrp that we'd nuke.
        for root in &roots {
            if crate::proc::process_exists(&src, *root) {
                let _ = crate::util::signal_pgid(*root, libc::SIGKILL);
            }
        }
    });
    stopping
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
        assert_eq!(m.running_game(), None);
    }

    #[test]
    fn running_game_reports_the_id_and_its_uptime() {
        let m = dummy_manager();
        *m.current_game_id.lock().unwrap() = Some("celeste".into());
        assert_eq!(m.running_game(), None, "not flagged running yet");
        *m.game_running.lock().unwrap() = true;
        assert_eq!(m.running_game(), Some(("celeste".into(), 0)));
        *m.game_started_at.lock().unwrap() =
            Some(Instant::now() - std::time::Duration::from_secs(90));
        assert_eq!(m.running_game(), Some(("celeste".into(), 90)));
    }

    #[test]
    fn stop_while_idle_latches_flag_and_clear_resets_it() {
        // Regression guard: a stop() with nothing running used to leave
        // `stop_requested` latched, and the next spawn_and_monitor watcher
        // would SIGKILL the freshly launched game's pgrp the moment its
        // wrapper child exited. A launch must clear the stale flag via
        // clear_stale_stop_request().
        let m = dummy_manager();
        m.stop().unwrap();
        assert!(m.stop_requested.load(Ordering::SeqCst));
        m.launch_exclusive(|| Ok(()), || Ok(()), || {}).unwrap();
        assert!(!m.stop_requested.load(Ordering::SeqCst));
    }

    #[test]
    fn signal_succeeded_returns_false_for_unknown_pid() {
        // UNIT-R-13a: signal_succeeded must return false for non-existent
        // PIDs. i32::MAX - 1 is far above kernel.pid_max, never assigned.
        assert!(!signal_succeeded((i32::MAX - 1) as u32, 0));
        assert!(!signal_group_succeeded((i32::MAX - 1) as u32, 0));
    }

    #[test]
    fn kill_process_tree_against_nonexistent_root_is_noop() {
        // We can't observe the side effect of `kill -9 <unknown>` directly,
        // but we can confirm the function returns cleanly without panic
        // when handed a PID that has no /proc entry.
        kill_process_tree(4294967294);
    }

    #[test]
    fn kill_process_tree_reaps_grandchildren_from_one_snapshot() {
        // Regression: the walk used to re-scan /proc per level and SIGKILL
        // children before the (still alive) parent, so a wrapper that forked
        // during the walk escaped. The tree is now snapshotted once and the
        // root is signalled first.
        let dir = tempfile::TempDir::new().unwrap();
        let pidfile = dir.path().join("inner.pid");
        let mut parent = std::process::Command::new("sh")
            .arg("-c")
            .arg(format!("sleep 30 & echo $! > {}; wait", pidfile.display()))
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn parent sh");
        let parent_pid = parent.id();

        // The shell writes its child's PID; poll until it lands.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        let inner_pid = loop {
            if let Ok(s) = std::fs::read_to_string(&pidfile) {
                if let Ok(pid) = s.trim().parse::<u32>() {
                    break pid;
                }
            }
            assert!(
                std::time::Instant::now() < deadline,
                "shell never reported its child pid"
            );
            std::thread::sleep(std::time::Duration::from_millis(50));
        };

        let src = crate::proc::LinuxProcSource;
        assert!(crate::proc::process_exists(&src, inner_pid));

        kill_process_tree(parent_pid);

        // The parent is our own child, so it lingers as a zombie until we
        // reap it; the grandchild is what proves the tree walk reached past
        // the root.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while crate::proc::process_exists(&src, inner_pid) && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let inner_gone = !crate::proc::process_exists(&src, inner_pid);

        let _ = parent.kill();
        let _ = parent.wait();
        let _ = crate::util::signal_pid(inner_pid, libc::SIGKILL);

        assert!(
            inner_gone,
            "grandchild pid={inner_pid} should have been SIGKILLed with the tree"
        );
    }

    // Quitting a Proton game left it running: Wine `setsid`s and double-forks
    // wineserver and the game, out of the process group and tree the stop
    // path killed. The escapee here does the same and ignores SIGTERM too.
    #[test]
    fn tagged_processes_are_killed_outside_the_group_and_tree() {
        let dir = tempfile::TempDir::new().unwrap();
        let pidfile = dir.path().join("escaped.pid");
        let tag = game_tag_entry();
        let (name, value) = tag.split_once('=').unwrap();
        let mut wrapper = std::process::Command::new("setsid")
            .arg("sh")
            .arg("-c")
            .arg(format!(
                "trap '' TERM; (sleep 30 & echo $! > {}) ; exit 0",
                pidfile.display()
            ))
            .env(name, value)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn setsid sh");
        let _ = wrapper.wait();

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        let escaped = loop {
            if let Some(pid) = std::fs::read_to_string(&pidfile)
                .ok()
                .and_then(|s| s.trim().parse::<u32>().ok())
            {
                break pid;
            }
            assert!(std::time::Instant::now() < deadline, "no pid written");
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        let src = crate::proc::LinuxProcSource;
        assert_eq!(
            crate::proc::find_processes_by_environ(&src, &tag),
            vec![escaped]
        );

        kill_tagged_processes(&tag);

        let deadline = std::time::Instant::now() + STOP_GRACE + std::time::Duration::from_secs(3);
        while crate::proc::process_exists(&src, escaped) && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let gone = !crate::proc::process_exists(&src, escaped);
        let _ = crate::util::signal_pid(escaped, libc::SIGKILL);
        assert!(gone, "escaped pid={escaped} survived the stop");
    }

    // A game was starting up when it was frozen, and its first child, too late
    // for the last look, played on behind the lock.
    #[test]
    fn freezing_waits_for_a_fork_that_is_under_way() {
        let game = std::cell::RefCell::new(vec![1]);
        let stopped = std::cell::RefCell::new(Vec::new());
        let looks = std::cell::Cell::new(0);
        let frozen = freeze_all(
            || game.borrow().clone(),
            |pid| {
                stopped.borrow_mut().push(pid);
                true
            },
            |_| {
                looks.set(looks.get() + 1);
                if looks.get() == 3 {
                    game.borrow_mut().push(2);
                }
                looks.get() >= 3
            },
        );
        assert!(frozen);
        assert_eq!(*stopped.borrow(), [1, 2]);
    }

    // One that waits for a disk doesn't stop, and the menu has to open.
    #[test]
    fn freezing_does_not_wait_forever() {
        let started = Instant::now();
        assert!(freeze_all(|| vec![1], |_| true, |_| false));
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
        assert!(!freeze_all(Vec::new, |_| true, |_| false));
    }

    /// Starts `script` with the launch tag `tag` in a session of its own, the
    /// way Wine starts the Windows game, and returns the PID it writes to
    /// `$PIDFILE` (whatever is left of it is killed with the test).
    struct Escaped {
        pid: u32,
        _dir: tempfile::TempDir,
    }

    impl Escaped {
        fn spawn(tag: &str, script: &str) -> Self {
            let dir = tempfile::TempDir::new().unwrap();
            let pidfile = dir.path().join("pid");
            let (name, value) = tag.split_once('=').unwrap();
            let mut wrapper = std::process::Command::new("setsid")
                .args(["sh", "-c", script])
                .env(name, value)
                .env("PIDFILE", &pidfile)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .expect("spawn setsid sh");
            let _ = wrapper.wait();
            let deadline = Instant::now() + std::time::Duration::from_secs(3);
            loop {
                if let Some(pid) = std::fs::read_to_string(&pidfile)
                    .ok()
                    .and_then(|s| s.trim().parse::<u32>().ok())
                {
                    return Self { pid, _dir: dir };
                }
                assert!(Instant::now() < deadline, "no pid written");
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }

        /// `T` while it is frozen.
        fn state(&self) -> Option<char> {
            crate::proc::read_state(&crate::proc::LinuxProcSource, self.pid)
        }
    }

    impl Drop for Escaped {
        fn drop(&mut self) {
            let _ = crate::util::signal_pid(self.pid, libc::SIGKILL);
        }
    }

    fn becomes(condition: impl Fn() -> bool) -> bool {
        let deadline = Instant::now() + std::time::Duration::from_secs(3);
        while Instant::now() < deadline {
            if condition() {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        false
    }

    // The menu, the idle prompt and a lock left a Proton game running behind
    // the launcher: only the process group was frozen, and Wine moves the game
    // out of it.
    #[test]
    fn pausing_freezes_what_left_the_process_group() {
        use std::os::unix::process::CommandExt;
        let m = dummy_manager();
        let tag = game_tag_entry();
        let game = Escaped::spawn(&tag, "(sleep 30 & echo $! > $PIDFILE); exit 0");
        let mut starter = std::process::Command::new("sleep")
            .arg("30")
            .process_group(0)
            .spawn()
            .unwrap();
        *m.game_tag.lock().unwrap() = Some(tag);
        *m.process_group.lock().unwrap() = Some(starter.id());

        m.pause().unwrap();
        let (paused, frozen) = (m.is_paused(), becomes(|| game.state() == Some('T')));
        let window_owner = m.unfreeze().unwrap();
        let running = becomes(|| game.state() == Some('S'));

        // Also once nothing is left in the group.
        let _ = starter.kill();
        let _ = starter.wait();
        m.pause().unwrap();
        let paused_alone = m.is_paused() && becomes(|| game.state() == Some('T'));

        assert!(paused);
        assert!(frozen, "the game kept running behind the menu");
        assert_eq!(window_owner, Some(starter.id()));
        assert!(running && paused_alone);
    }

    // Only Steam's wrapper was frozen. The game went on behind the menu, and got
    // every press meant for the menu.
    #[test]
    fn pausing_freezes_a_steam_game_not_only_steams_wrapper() {
        let m = dummy_manager();
        // No real app has such an id, and no other test uses it.
        let app_id = 4_300_000_000 + u64::from(std::process::id());
        let game = Escaped::spawn(
            &game_tag_entry(),
            &format!("(sh -c 'sleep 30 & echo $! > $PIDFILE; wait' sh AppId={app_id} &); exit 0"),
        );
        let wrapper = crate::proc::find_process_by_cmdline(
            &crate::proc::LinuxProcSource,
            &format!("AppId={app_id}\0"),
        );
        assert!(wrapper.is_some_and(|pid| pid != game.pid));
        *m.current_steam_app_id.lock().unwrap() = Some(app_id);
        *m.watched_pid.lock().unwrap() = wrapper;

        m.pause().unwrap();
        let frozen = m.is_paused() && becomes(|| game.state() == Some('T'));
        let window_owner = m.unfreeze().unwrap();
        let running = !m.is_paused() && becomes(|| game.state() == Some('S'));
        assert!(frozen, "the game kept running behind the menu");
        assert!(running);
        assert_eq!(window_owner, wrapper);
    }

    // Guide, or a lock, in the seconds a game takes to close: frozen, it could
    // not save any more and was killed.
    #[test]
    fn a_game_being_closed_is_not_frozen() {
        use std::os::unix::process::CommandExt;
        let m = dummy_manager();
        let tag = game_tag_entry();
        let dir = tempfile::TempDir::new().unwrap();
        let saved = dir.path().join("saved");
        let _game = Escaped::spawn(
            &tag,
            &format!(
                "(sh -c 'trap \"sleep 0.3; echo yes > {}; exit\" TERM; echo $$ > $PIDFILE; \
                 while :; do sleep 0.05; done' &); exit 0",
                saved.display()
            ),
        );
        let mut starter = std::process::Command::new("sleep")
            .arg("30")
            .process_group(0)
            .spawn()
            .unwrap();
        *m.game_tag.lock().unwrap() = Some(tag);
        *m.process_group.lock().unwrap() = Some(starter.id());

        m.stop().unwrap();
        m.pause().unwrap();
        let has_saved = becomes(|| saved.exists());
        let _ = starter.kill();
        let _ = starter.wait();
        assert!(!m.is_paused());
        assert!(has_saved);
    }

    // Steam takes its time to start a game: until then the launcher is what is
    // on screen.
    #[test]
    fn a_game_is_in_play_once_it_has_a_process_and_is_not_paused() {
        let m = dummy_manager();
        assert!(!m.in_play());
        *m.game_running.lock().unwrap() = true;
        assert!(!m.in_play(), "still being started by Steam");
        *m.watched_pid.lock().unwrap() = Some(1234);
        assert!(m.in_play());
        *m.game_paused.lock().unwrap() = true;
        assert!(!m.in_play(), "behind the menu");
        *m.game_paused.lock().unwrap() = false;
        *m.watched_pid.lock().unwrap() = None;
        *m.process_group.lock().unwrap() = Some(1234);
        assert!(m.in_play());
    }

    #[test]
    fn a_paused_game_can_still_save_when_it_is_closed() {
        let tag = game_tag_entry();
        let dir = tempfile::TempDir::new().unwrap();
        let saved = dir.path().join("saved");
        let game = Escaped::spawn(
            &tag,
            &format!(
                "(sh -c 'trap \"echo yes > {}; exit\" TERM; echo $$ > $PIDFILE; \
                 while :; do sleep 0.05; done' &); exit 0",
                saved.display()
            ),
        );
        crate::util::signal_pid(game.pid, libc::SIGSTOP).unwrap();
        assert!(becomes(|| game.state() == Some('T')));
        kill_tagged_processes(&tag);
        assert!(becomes(|| saved.exists()));
    }

    #[test]
    fn a_paused_steam_game_can_still_save_when_it_is_closed() {
        // No real app has such an id: the sweep only matches this process.
        let app_id = 4_100_000_000 + u64::from(std::process::id());
        let dir = tempfile::TempDir::new().unwrap();
        let saved = dir.path().join("saved");
        let game = Escaped::spawn(
            &game_tag_entry(),
            &format!(
                "(sh -c 'trap \"echo yes > {}; exit\" TERM; echo $$ > $PIDFILE; \
                 while :; do sleep 0.05; done' sh AppId={app_id} &); exit 0",
                saved.display()
            ),
        );
        crate::util::signal_pid(game.pid, libc::SIGSTOP).unwrap();
        assert!(becomes(|| game.state() == Some('T')));
        kill_steam_app(app_id);
        assert!(becomes(|| saved.exists()));
    }

    #[test]
    fn a_launch_in_progress_refuses_another_one() {
        let m = Arc::new(dummy_manager());
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let first = {
            let m = Arc::clone(&m);
            std::thread::spawn(move || {
                m.launch_exclusive(
                    || {
                        entered_tx.send(()).unwrap();
                        release_rx.recv().unwrap();
                        Ok(())
                    },
                    || Ok(()),
                    || panic!("the first launch succeeded"),
                )
            })
        };
        entered_rx.recv().unwrap();
        let cleaned_up = std::cell::Cell::new(false);
        let second = m.launch_exclusive(
            || panic!("must not prepare while another launch runs"),
            || Ok(()),
            || cleaned_up.set(true),
        );
        assert!(matches!(second, Err(LauncherError::AlreadyRunning)));
        assert!(!cleaned_up.get(), "a refused launch undoes nothing");
        release_tx.send(()).unwrap();
        first.join().unwrap().unwrap();
    }

    fn running(m: &GameProcessManager, restartable: bool) {
        let mut game = crate::types::sample_game(
            "celeste",
            vec![crate::types::Launcher::Steam {
                app_id: 1,
                args: vec![],
            }],
        );
        let mut launch_option = game.launch_options.remove(0);
        launch_option.restartable = restartable;
        *m.game_running.lock().unwrap() = true;
        *m.session_launch.lock().unwrap() = Some(SessionLaunch {
            request: LaunchRequest {
                game_id: "celeste".into(),
                option: Some(0),
                launch_option,
                asked_at: Instant::now(),
            },
            restart: false,
        });
    }

    fn restart_wanted(m: &GameProcessManager) -> bool {
        m.session_launch.lock().unwrap().as_ref().unwrap().restart
    }

    #[test]
    fn the_started_event_says_what_was_started() {
        let m = dummy_manager();
        m.pretend_launched("celeste", Instant::now());
        running(&m, true);
        let started = std::cell::Cell::new(None);
        m.with_running_game(|game| started.set(Some(serde_json::json!(game))));
        let started = started.take().expect("a game is running");
        assert_eq!(
            (&started["option"], &started["restartable"]),
            (&0.into(), &true.into())
        );
        assert_eq!(started["launchOption"]["type"], "steam");
    }

    #[test]
    fn only_a_restartable_game_is_closed_for_a_restart() {
        let m = dummy_manager();
        assert!(m.restart().is_err(), "nothing is running");

        running(&m, false);
        assert!(m.restart().is_err());
        assert!(!restart_wanted(&m));
        assert!(
            !m.stop_requested.load(Ordering::SeqCst),
            "a refused restart must leave the game alone"
        );

        running(&m, true);
        m.restart().unwrap();
        assert!(restart_wanted(&m));
        assert!(m.stop_requested.load(Ordering::SeqCst));
    }

    #[test]
    fn closing_a_game_calls_off_its_restart() {
        let m = dummy_manager();
        running(&m, true);
        m.restart().unwrap();
        m.stop().unwrap();
        assert!(!restart_wanted(&m));
    }

    #[test]
    fn nothing_gets_between_the_two_sessions_of_a_restart() {
        let m = dummy_manager();
        m.restarting.store(true, Ordering::SeqCst);
        assert!(m.is_running_or_launching());
        assert_eq!(m.while_idle(|| panic!("restarting")), None::<()>);
        let other = m.launch_exclusive(|| panic!("restarting"), || Ok(()), || {});
        assert!(matches!(other, Err(LauncherError::AlreadyRunning)));

        let r = m.relaunch_exclusive(|| Ok(()), || Err(LauncherError::Other("no".into())), || {});
        assert!(r.is_err());
        assert!(!m.is_restarting(), "a failed restart is over too");
        assert_eq!(m.while_idle(|| 7), Some(7));
    }

    #[test]
    fn a_stop_while_a_launch_is_prepared_calls_it_off() {
        let m = dummy_manager();
        let cleaned_up = std::cell::Cell::new(false);
        let r = m.launch_exclusive(
            || m.stop(),
            || panic!("started although it was closed"),
            || cleaned_up.set(true),
        );
        assert!(matches!(r, Err(LauncherError::Cancelled)), "{r:?}");
        assert!(cleaned_up.get());
        // It was meant for that launch only.
        m.launch_exclusive(|| Ok(()), || Ok(()), || panic!("must start"))
            .unwrap();
    }

    #[test]
    fn a_stop_while_the_process_is_started_still_closes_it() {
        let m = dummy_manager();
        let game = std::cell::RefCell::new(None);
        m.launch_exclusive(
            || Ok(()),
            || {
                // Too early to find anything.
                m.stop()?;
                let child = std::process::Command::new("sleep").arg("30").spawn()?;
                *m.watched_pid.lock().unwrap() = Some(child.id());
                *game.borrow_mut() = Some(child);
                Ok(())
            },
            || {},
        )
        .unwrap();
        let mut game = game.into_inner().unwrap();
        let closed = becomes(|| {
            crate::proc::read_state(&crate::proc::LinuxProcSource, game.id()) == Some('Z')
        });
        let _ = game.kill();
        let _ = game.wait();
        assert!(closed);
    }

    #[test]
    fn a_stop_between_the_two_sessions_of_a_restart_calls_it_off() {
        let m = dummy_manager();
        m.restarting.store(true, Ordering::SeqCst);
        m.stop().unwrap();
        let r = m.relaunch_exclusive(|| panic!("closed"), || Ok(()), || {});
        assert!(matches!(r, Err(LauncherError::Cancelled)), "{r:?}");
        assert!(!m.is_restarting());
    }

    #[test]
    fn a_failed_launch_undoes_its_preparation() {
        let m = dummy_manager();
        let cleaned_up = std::cell::Cell::new(false);
        let r = m.launch_exclusive(
            || Ok(()),
            || Err(LauncherError::Other("spawn failed".into())),
            || cleaned_up.set(true),
        );
        assert!(r.is_err());
        assert!(cleaned_up.get());
    }

    #[test]
    fn packages_change_only_while_idle() {
        let m = Arc::new(dummy_manager());
        assert_eq!(m.while_idle(|| 7), Some(7));

        *m.game_running.lock().unwrap() = true;
        assert_eq!(m.while_idle(|| panic!("a game is running")), None::<()>);
        *m.game_running.lock().unwrap() = false;

        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let launch = {
            let m = Arc::clone(&m);
            std::thread::spawn(move || {
                m.launch_exclusive(
                    || {
                        entered_tx.send(()).unwrap();
                        release_rx.recv().unwrap();
                        Ok(())
                    },
                    || Ok(()),
                    || {},
                )
            })
        };
        entered_rx.recv().unwrap();
        assert_eq!(m.while_idle(|| panic!("a launch is under way")), None::<()>);
        release_tx.send(()).unwrap();
        launch.join().unwrap().unwrap();
    }

    #[test]
    fn a_launch_waits_for_packages_to_change() {
        let m = Arc::new(dummy_manager());
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let applied = Arc::new(AtomicBool::new(false));
        let apply = {
            let (m, applied) = (Arc::clone(&m), Arc::clone(&applied));
            std::thread::spawn(move || {
                m.while_idle(|| {
                    entered_tx.send(()).unwrap();
                    release_rx.recv().unwrap();
                    applied.store(true, Ordering::SeqCst);
                })
            })
        };
        entered_rx.recv().unwrap();
        let launch = {
            let (m, applied) = (Arc::clone(&m), Arc::clone(&applied));
            std::thread::spawn(move || {
                m.launch_exclusive(
                    || {
                        assert!(applied.load(Ordering::SeqCst), "launched mid-change");
                        Ok(())
                    },
                    || Ok(()),
                    || {},
                )
            })
        };
        std::thread::sleep(std::time::Duration::from_millis(50));
        release_tx.send(()).unwrap();
        assert_eq!(apply.join().unwrap(), Some(()));
        launch.join().unwrap().unwrap();
    }
}
