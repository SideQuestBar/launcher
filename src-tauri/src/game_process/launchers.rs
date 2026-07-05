// SPDX-License-Identifier: GPL-3.0-or-later
//! Per-launcher-variant launch routines and the public `launch()` dispatcher.
//!
//! Each routine here is responsible for spawning the game process (or
//! finding it via `/proc` scan, in the case of Steam / emulator AppImages
//! that re-fork internally), wiring up stdout/stderr capture where
//! applicable, and spawning a watcher thread that emits `game_started` /
//! `game_stopped` events to the frontend.
//!
//! The [`super::GameProcessManager`] state fields are mutated directly via
//! the `pub(super)` visibility set in [`super::mod`]; that's intentional -
//! the launchers all juggle the same small set of locks (current_game_id,
//! game_running, game_started_at, watched_pid, …), and an abstraction over
//! them would be more noise than the handful of direct call sites save.

use super::GameProcessManager;
use crate::config::{expand_tilde, RunnersConfig};
use crate::mqtt_state::SharedLauncherState;
use crate::types::{
    GameLogPayload, GameStartedPayload, GameStoppedPayload, Launcher, LauncherError, LauncherStatus,
};
use std::{
    io::{BufRead, BufReader},
    os::unix::process::CommandExt,
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::Instant,
};
use tauri::Emitter;

use crate::util::lock_or_recover;

/// Shared cleanup tail for every watcher thread: clears the per-launch
/// tracking state, persists playtime, flips the launcher back to Menu, and
/// emits `game_stopped`. Returns the game id and elapsed seconds so each
/// watcher can add its own context to the exit log line. The three watcher
/// tails had already drifted apart once (a stale `stop_requested` reset was
/// missing from one of them) - keep all common steps in here.
#[allow(clippy::too_many_arguments)]
fn finish_session(
    app_handle: &tauri::AppHandle,
    shared: &SharedLauncherState,
    running: &Mutex<bool>,
    game_id: &Mutex<Option<String>>,
    started: &Mutex<Option<Instant>>,
    watched: &Mutex<Option<u32>>,
    process_group: &Mutex<Option<u32>>,
    playtime: &crate::playtime::PlaytimeStore,
    exit_code: Option<i32>,
) -> (String, u64) {
    *lock_or_recover(watched) = None;
    *lock_or_recover(process_group) = None;

    let elapsed_secs = lock_or_recover(started)
        .take()
        .map(|i| i.elapsed().as_secs())
        .unwrap_or(0);
    let gid = lock_or_recover(game_id).take().unwrap_or_default();
    if !gid.is_empty() && elapsed_secs > 0 {
        playtime.add(&gid, elapsed_secs);
    }
    *lock_or_recover(running) = false;

    shared.set_status_and_game(LauncherStatus::Menu, None);
    let _ = app_handle.emit(
        "game_stopped",
        GameStoppedPayload {
            game_id: gid.clone(),
            exit_code,
        },
    );
    (gid, elapsed_secs)
}

/// Give the compositor a beat to react to the game window disappearing,
/// then pull focus back to the launcher.
fn refocus_launcher_after_exit(app_handle: &tauri::AppHandle) {
    std::thread::sleep(std::time::Duration::from_millis(200));
    crate::window_utils::focus_launcher(app_handle);
}

/// Allowlist of environment-variable prefixes that may be set via the
/// per-game `extraEnv` field for Proton launches. A malicious or careless
/// config could otherwise inject `LD_PRELOAD=/tmp/evil.so` or rewrite `PATH`
/// for the spawned child. Vars outside the allowlist are dropped with a
/// `warn!` so the operator sees what was rejected.
const PROTON_ENV_ALLOWLIST_PREFIXES: &[&str] = &[
    "DXVK_",
    "PROTON_",
    "PROTONFIXES_",
    "VKD3D_",
    "VK_",
    "WINE",
    "STEAM_",
    "MANGOHUD",
    "SDL_",
    "RADV_",
    "MESA_",
    "__GL",
    "__NV_",
    "GAMEMODE",
    "GAMESCOPE_",
];

fn proton_env_allowed(name: &str) -> bool {
    PROTON_ENV_ALLOWLIST_PREFIXES
        .iter()
        .any(|p| name.starts_with(p))
}

/// Build DuckStation's argv: the configured switches, then `--`, then the
/// disc path. DuckStation documents its usage as `[parameters] [--] [boot
/// filename]`; the `--` separator is what makes a path containing spaces or a
/// leading dash be treated as the disc to boot rather than as an unknown
/// switch (which leaves DuckStation sitting on its own UI instead of starting
/// the game). The separator is harmless for plain paths, so it's always added.
fn duckstation_args(args: &[String], iso_path: &str) -> Vec<String> {
    let mut argv: Vec<String> = args.to_vec();
    argv.push("--".to_string());
    argv.push(iso_path.to_string());
    argv
}

/// Env vars a bundle/AppImage exports for *its own* runtime. If the launcher
/// itself runs from an AppImage or Tauri bundle, these point at the launcher's
/// libraries and AppDir; inherited by a spawned game they make it resolve the
/// launcher's libs instead of its own, surfacing as dynamic-linker "undefined
/// symbol" crashes (e.g. an emulator AppImage picking up the launcher's libpng
/// and dying on `png_get_num_frames`). Strip them so each game starts clean.
const LEAKED_RUNTIME_ENV_VARS: &[&str] = &[
    "LD_LIBRARY_PATH",
    "LD_PRELOAD",
    "APPDIR",
    "APPIMAGE",
    "ARGV0",
    "OWD",
];

fn sanitize_child_env(cmd: &mut Command) {
    for var in LEAKED_RUNTIME_ENV_VARS {
        cmd.env_remove(var);
    }
}

impl GameProcessManager {
    pub fn launch(
        &self,
        launcher: &Launcher,
        game_id: &str,
        app_handle: tauri::AppHandle,
        shared: Arc<SharedLauncherState>,
        runners: &RunnersConfig,
    ) -> Result<(), LauncherError> {
        let mut running = self
            .game_running
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)?;
        if *running {
            return Err(LauncherError::AlreadyRunning);
        }
        self.clear_stale_stop_request();

        match launcher {
            Launcher::Steam { app_id } => {
                self.launch_steam(*app_id, game_id, app_handle, &mut running, shared)
            }
            Launcher::Executable { path, args } => {
                let mut cmd = Command::new(path);
                cmd.args(args);
                self.spawn_and_monitor(cmd, path, game_id, app_handle, &mut running, shared)
            }
            Launcher::Pcsx2 {
                iso_path,
                extra_args,
            } => {
                let bin = expand_tilde(&runners.pcsx2.app_image);
                let args = extra_args.as_ref().unwrap_or(&runners.pcsx2.default_args);
                let mut cmd = Command::new(&bin);
                cmd.args(args).arg(iso_path);
                self.launch_with_iso_scan(
                    cmd,
                    &bin,
                    iso_path,
                    game_id,
                    app_handle,
                    &mut running,
                    shared,
                )
            }
            Launcher::DuckStation {
                iso_path,
                extra_args,
            } => {
                let bin = expand_tilde(&runners.duckstation.app_image);
                let args = extra_args
                    .as_ref()
                    .unwrap_or(&runners.duckstation.default_args);
                let mut cmd = Command::new(&bin);
                cmd.args(duckstation_args(args, iso_path));
                self.launch_with_iso_scan(
                    cmd,
                    &bin,
                    iso_path,
                    game_id,
                    app_handle,
                    &mut running,
                    shared,
                )
            }
            Launcher::Proton {
                exe,
                prefix,
                extra_env,
                extra_args,
            } => self.launch_proton(
                exe,
                prefix.as_deref(),
                extra_env,
                extra_args.as_ref().map(Vec::as_slice),
                runners,
                game_id,
                app_handle,
                &mut running,
                shared,
            ),
        }
    }

    /// Launches a Steam game and tracks it via two independent signals so a
    /// single failure path (slow Steam cold-start, Flatpak/Snap sandboxing,
    /// reaper PID hidden, …) doesn't leave an orphan running with no UI to
    /// kill it.
    ///
    /// **Discovery (unbounded):** poll for either
    /// 1. any `/proc` entry whose cmdline contains `AppId=<id>\0` (Steam
    ///    reaper, `pressure-vessel-wrap`, etc.), **or**
    /// 2. Steam flipping `StateAppRunning` in `appmanifest_<id>.acf`.
    ///
    /// Either is sufficient to declare the game launched. There is
    /// deliberately no deadline: Steam may cold-boot or sit installing an
    /// update for many minutes before the game starts, and a timeout would
    /// flip the launcher back to Menu while the game later comes up
    /// untracked. The loop instead polls
    /// [`super::GameProcessManager::stop_requested`] every 500 ms so the
    /// user can always cancel via the in-game menu (Exit game); the
    /// in-game idle auto-close prompt is the backstop for a launch nobody
    /// is waiting on.
    ///
    /// **Monitoring:** poll the PID signal every second. The game is
    /// considered stopped after `STEAM_STOPPED_CONSECUTIVE_POLLS`
    /// consecutive polls report no live `AppId=<id>` PIDs. The
    /// `StateAppRunning` flag is intentionally **not** required to be
    /// clear, because Steam can leave it stale after a crash or when Steam
    /// itself is killed - relying on it would pin the launcher to
    /// "Playing" forever.
    ///
    /// **Stop:** the manager's `stop()` runs a comprehensive cmdline-based
    /// sweep (see [`super::kill_steam_app`]) and sets `stop_requested` so
    /// the watcher can abort discovery / monitoring promptly.
    fn launch_steam(
        &self,
        app_id: u64,
        game_id: &str,
        app_handle: tauri::AppHandle,
        running: &mut std::sync::MutexGuard<bool>,
        shared: Arc<SharedLauncherState>,
    ) -> Result<(), LauncherError> {
        // Steam treats `steam://rungameid/0` as Spacewar (Valve's test app),
        // so a YAML typo `appId: 0` silently launches an unrelated game and
        // pins the launcher to "Playing" forever waiting for a PID that
        // doesn't share the AppId=0 needle. Reject upfront.
        if app_id == 0 {
            return Err(LauncherError::ProcessSpawnFailed(format!(
                "Invalid Steam appId 0 for game '{game_id}' - set a real appId in config.yaml"
            )));
        }
        const STEAM_DISCOVERY_INTERVAL_MS: u64 = 500;
        const STEAM_DISCOVERY_HEARTBEAT_SECS: u64 = 30;
        const STEAM_MONITOR_INTERVAL_MS: u64 = 1000;
        // Consecutive "no AppId=<id> PIDs" polls required before declaring
        // the game gone. At 1 s/poll this is a 5 s grace period - long
        // enough to ride out reaper-exit / child-spawn races, short enough
        // that users don't notice on a normal quit.
        const STEAM_STOPPED_CONSECUTIVE_POLLS: u32 = 5;

        // Publish all our tracking state BEFORE the xdg-open spawn so a
        // user clicking Stop in the brief window between launch and the
        // watcher starting is guaranteed to find `current_steam_app_id`
        // and run a sweep against the just-spawned game.
        **running = true;
        *self
            .current_game_id
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)? = Some(game_id.to_string());
        *self
            .current_steam_app_id
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)? = Some(app_id);

        shared.set_status_and_game(LauncherStatus::Playing, Some(game_id.to_string()));
        *self
            .game_started_at
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)? = Some(Instant::now());

        let url = format!("steam://rungameid/{app_id}");
        if let Err(e) = Command::new("xdg-open")
            .arg(&url)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            // Roll back the state we published before the spawn so the
            // launcher doesn't get stuck thinking a game is running.
            **running = false;
            if let Ok(mut g) = self.current_game_id.lock() {
                *g = None;
            }
            if let Ok(mut s) = self.current_steam_app_id.lock() {
                *s = None;
            }
            if let Ok(mut t) = self.game_started_at.lock() {
                *t = None;
            }
            shared.set_status_and_game(LauncherStatus::Menu, None);
            return Err(LauncherError::ProcessSpawnFailed(format!(
                "Failed to open Steam URL: {e}"
            )));
        }

        log::info!("Steam game '{game_id}' opened via {url}");

        let _ = app_handle.emit(
            "game_started",
            GameStartedPayload {
                game_id: game_id.to_string(),
            },
        );

        let running_arc = Arc::clone(&self.game_running);
        let game_id_arc = Arc::clone(&self.current_game_id);
        let watched_arc = Arc::clone(&self.watched_pid);
        let process_group_arc = Arc::clone(&self.process_group);
        let steam_app_id_arc = Arc::clone(&self.current_steam_app_id);
        let stop_requested_arc = Arc::clone(&self.stop_requested);
        let shared_arc = Arc::clone(&shared);
        let started_arc = Arc::clone(&self.game_started_at);
        let playtime_arc = Arc::clone(&self.playtime);
        let needle = format!("AppId={app_id}\0");
        let gid = game_id.to_string();

        std::thread::spawn(move || {
            let proc_src = crate::proc::LinuxProcSource;
            let manifest_path = crate::steam::find_appmanifest(app_id);
            if manifest_path.is_none() {
                log::warn!(
                    "Steam appmanifest_{app_id}.acf not found in any known library - \
                     falling back to PID-only detection. \
                     Check ~/.steam, ~/.local/share/Steam, Flatpak, Snap installs."
                );
            }

            // ---------- Discovery phase ----------
            // Unbounded - see the launch_steam doc comment. Ends only on a
            // positive signal or a stop request.
            let discovery_started = std::time::Instant::now();
            let mut next_heartbeat_secs = STEAM_DISCOVERY_HEARTBEAT_SECS;
            let mut detected_via: Option<&'static str> = None;
            loop {
                if stop_requested_arc.load(std::sync::atomic::Ordering::SeqCst) {
                    log::info!(
                        "Steam game '{gid}' (AppId={app_id}) discovery aborted by stop request"
                    );
                    break;
                }
                let pids = crate::proc::find_processes_by_cmdline(&proc_src, &needle);
                if !pids.is_empty() {
                    if let Ok(mut watched) = watched_arc.lock() {
                        *watched = Some(pids[0]);
                    }
                    detected_via = Some("cmdline");
                    log::info!(
                        "Steam game '{}' discovered via cmdline scan: {} pid(s) ({:?})",
                        gid,
                        pids.len(),
                        pids
                    );
                    break;
                }
                if let Some(path) = manifest_path.as_ref() {
                    if crate::steam::read_app_running(path) == Some(true) {
                        detected_via = Some("acf");
                        log::info!(
                            "Steam game '{gid}' discovered via appmanifest StateAppRunning bit"
                        );
                        break;
                    }
                }
                let waited_secs = discovery_started.elapsed().as_secs();
                if waited_secs >= next_heartbeat_secs {
                    log::info!(
                        "Steam game '{gid}' (AppId={app_id}) not up after {waited_secs}s - \
                         still waiting (Steam may be installing an update); cancel via the \
                         in-game menu if needed"
                    );
                    next_heartbeat_secs = waited_secs + STEAM_DISCOVERY_HEARTBEAT_SECS;
                }
                std::thread::sleep(std::time::Duration::from_millis(
                    STEAM_DISCOVERY_INTERVAL_MS,
                ));
            }

            // ---------- Monitoring phase ----------
            // Skipped entirely on stop-during-discovery; the cleanup tail
            // still runs in that case.
            if detected_via.is_some() {
                let mut consecutive_stopped = 0u32;
                loop {
                    std::thread::sleep(std::time::Duration::from_millis(STEAM_MONITOR_INTERVAL_MS));

                    // Honour an in-flight stop request without waiting out
                    // the consecutive-idle hysteresis.
                    if stop_requested_arc.load(std::sync::atomic::Ordering::SeqCst) {
                        log::info!(
                            "Steam game '{gid}' (AppId={app_id}) monitoring aborted by stop request"
                        );
                        break;
                    }

                    let pids = crate::proc::find_processes_by_cmdline(&proc_src, &needle);

                    // Keep `watched_pid` pointing at a live AppId-matching
                    // process so pause/resume (which target a single PID)
                    // continue to work as long as something is alive.
                    if let Ok(mut watched) = watched_arc.lock() {
                        *watched = pids.first().copied();
                    }

                    // PID-only exit signal. The ACF `StateAppRunning` bit
                    // is consulted only for *discovery*: relying on it for
                    // exit would pin us to "Playing" whenever Steam fails
                    // to clear it (a known quirk after crashes or when
                    // Steam itself is killed mid-game).
                    if pids.is_empty() {
                        consecutive_stopped += 1;
                        if consecutive_stopped >= STEAM_STOPPED_CONSECUTIVE_POLLS {
                            log::info!(
                                "Steam game '{gid}' (AppId={app_id}) confirmed stopped after {consecutive_stopped} consecutive idle polls"
                            );
                            break;
                        }
                    } else {
                        consecutive_stopped = 0;
                    }
                }
            }

            // ---------- Cleanup ----------
            // If we exited because stop() was requested (either during
            // discovery or monitoring), do a final sweep to catch any
            // AppId-matching processes that Steam may have spawned in the
            // race window between stop() and this thread reading the
            // flag. stop()'s own kill_steam_app may have run too early
            // (game not yet spawned by Steam), so this second pass is the
            // belt-and-suspenders that prevents orphans on fast stops.
            if stop_requested_arc.load(std::sync::atomic::Ordering::SeqCst) {
                log::info!("Steam game (AppId={app_id}) cleanup running final kill_steam_app sweep after stop request");
                super::kill_steam_app(app_id);
            }

            if let Ok(mut sid) = steam_app_id_arc.lock() {
                *sid = None;
            }
            let (gid_final, elapsed_secs) = finish_session(
                &app_handle,
                &shared_arc,
                &running_arc,
                &game_id_arc,
                &started_arc,
                &watched_arc,
                &process_group_arc,
                &playtime_arc,
                None,
            );
            log::info!("Steam game '{gid_final}' stopped after {elapsed_secs}s");
            refocus_launcher_after_exit(&app_handle);
        });

        Ok(())
    }

    // Shared by PCSX2 and DuckStation: spawn the AppImage wrapper, reap it
    // immediately, then watch the actual emulator process by its cmdline.
    #[allow(clippy::too_many_arguments)]
    fn launch_with_iso_scan(
        &self,
        mut cmd: Command,
        label: &str,
        iso_path: &str,
        game_id: &str,
        app_handle: tauri::AppHandle,
        running: &mut std::sync::MutexGuard<bool>,
        shared: Arc<SharedLauncherState>,
    ) -> Result<(), LauncherError> {
        // Spawn the process but don't monitor the direct child - emulators launched via AppImage
        // may re-fork internally, causing the spawned wrapper to exit immediately while the real
        // emulator keeps running. Instead we scan /proc for the process that has iso_path in its
        // cmdline, mirroring how the Steam launcher watches the reaper.
        log::info!(
            "Launching iso-scan game '{}': {} {:?}",
            game_id,
            label,
            cmd.get_args().collect::<Vec<_>>()
        );
        sanitize_child_env(&mut cmd);
        let mut child = cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                LauncherError::ProcessSpawnFailed(format!("Failed to launch '{}': {}", label, e))
            })?;

        // Capture the emulator's stdout/stderr so launch failures (missing
        // BIOS, unreadable disc image, AppImage/FUSE errors) land in the log
        // instead of vanishing. Without readers draining these pipes a chatty
        // emulator could also block on a full pipe buffer.
        if let Some(out) = child.stdout.take() {
            let handle = app_handle.clone();
            let gid = game_id.to_string();
            std::thread::spawn(move || {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    log::info!("[{}] {}", gid, line);
                    let _ = handle.emit(
                        "game_log",
                        GameLogPayload {
                            stream: "stdout".into(),
                            line,
                        },
                    );
                }
            });
        }
        if let Some(err) = child.stderr.take() {
            let handle = app_handle.clone();
            let gid = game_id.to_string();
            std::thread::spawn(move || {
                for line in BufReader::new(err).lines().map_while(Result::ok) {
                    log::warn!("[{}] {}", gid, line);
                    let _ = handle.emit(
                        "game_log",
                        GameLogPayload {
                            stream: "stderr".into(),
                            line,
                        },
                    );
                }
            });
        }

        // Reap the direct child in the background to avoid a zombie.
        std::thread::spawn(move || {
            let _ = child.wait();
        });

        log::info!("Game '{}' started via iso-scan: {}", game_id, label);

        **running = true;
        *self
            .current_game_id
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)? = Some(game_id.to_string());

        shared.set_status_and_game(LauncherStatus::Playing, Some(game_id.to_string()));
        *self
            .game_started_at
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)? = Some(Instant::now());

        let _ = app_handle.emit(
            "game_started",
            GameStartedPayload {
                game_id: game_id.to_string(),
            },
        );

        let running_arc = Arc::clone(&self.game_running);
        let game_id_arc = Arc::clone(&self.current_game_id);
        let watched_arc = Arc::clone(&self.watched_pid);
        let process_group_arc = Arc::clone(&self.process_group);
        let stop_requested_arc = Arc::clone(&self.stop_requested);
        let shared_arc = Arc::clone(&shared);
        let started_arc = Arc::clone(&self.game_started_at);
        let playtime_arc = Arc::clone(&self.playtime);
        let needle = iso_path.to_string();
        let gid = game_id.to_string();

        std::thread::spawn(move || {
            let proc_src = crate::proc::LinuxProcSource;
            // Unbounded scan: first-run AppImage/FUSE extraction or a slow
            // disk can push emulator startup well past any small timeout,
            // and giving up would flip the launcher to Menu while the
            // emulator comes up untracked moments later. The loop ends on a
            // match or a user cancel (stop_requested); a startup crash is
            // visible via the captured stderr and leaves the user one
            // cancel away from the menu.
            const SCAN_HEARTBEAT_SECS: u64 = 30;
            let scan_started = std::time::Instant::now();
            let mut next_heartbeat_secs = SCAN_HEARTBEAT_SECS;
            let mut emu_pid: Option<u32> = None;
            let mut aborted = false;
            loop {
                if stop_requested_arc.load(std::sync::atomic::Ordering::SeqCst) {
                    log::info!("Emulator scan for '{gid}' aborted by stop request");
                    aborted = true;
                    break;
                }
                if let Some(pid) = crate::proc::find_process_by_cmdline(&proc_src, &needle) {
                    emu_pid = Some(pid);
                    break;
                }
                let waited_secs = scan_started.elapsed().as_secs();
                if waited_secs >= next_heartbeat_secs {
                    log::info!(
                        "Emulator process for '{gid}' (iso='{needle}') not up after \
                         {waited_secs}s - still waiting; cancel via the in-game menu if needed"
                    );
                    next_heartbeat_secs = waited_secs + SCAN_HEARTBEAT_SECS;
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
            }

            if let Some(pid) = emu_pid {
                log::info!("Emulator process found for '{}': pid={}", gid, pid);
                *lock_or_recover(&watched_arc) = Some(pid);
                while crate::proc::process_exists(&proc_src, pid) {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                }
                log::info!("Emulator process for '{}' (pid={}) exited", gid, pid);
                *lock_or_recover(&watched_arc) = None;
            } else if aborted {
                // The emulator may have appeared in the race window between
                // the last scan and the stop request - sweep by cmdline so a
                // cancel never leaves an orphan running behind the menu.
                for pid in crate::proc::find_processes_by_cmdline(&proc_src, &needle) {
                    super::kill_process_tree(pid);
                }
            }

            let (gid_final, elapsed_secs) = finish_session(
                &app_handle,
                &shared_arc,
                &running_arc,
                &game_id_arc,
                &started_arc,
                &watched_arc,
                &process_group_arc,
                &playtime_arc,
                None,
            );
            log::info!("Game '{}' stopped after {}s", gid_final, elapsed_secs);
            refocus_launcher_after_exit(&app_handle);
        });

        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn launch_proton(
        &self,
        exe: &str,
        prefix: Option<&str>,
        extra_env: &std::collections::HashMap<String, String>,
        extra_args: Option<&[String]>,
        runners: &RunnersConfig,
        game_id: &str,
        app_handle: tauri::AppHandle,
        running: &mut std::sync::MutexGuard<bool>,
        shared: Arc<SharedLauncherState>,
    ) -> Result<(), LauncherError> {
        let steam_root = expand_tilde(&runners.proton.steam_root);
        let proton_bin = format!(
            "{}/steamapps/common/{}/proton",
            steam_root, runners.proton.version
        );

        let exe_expanded = expand_tilde(exe);
        let game_name = std::path::Path::new(&exe_expanded)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("game");

        let prefix_path = match prefix {
            Some(p) => expand_tilde(p),
            None => {
                let prefix_root = expand_tilde(&runners.proton.prefix_root);
                format!("{}/{}", prefix_root, game_name)
            }
        };

        std::fs::create_dir_all(&prefix_path).map_err(|e| {
            LauncherError::Io(format!(
                "Failed to create Proton prefix '{}': {}",
                prefix_path, e
            ))
        })?;

        let mut cmd = Command::new(&proton_bin);
        cmd.arg("run").arg(&exe_expanded);
        if let Some(args) = extra_args {
            cmd.args(args);
        }
        cmd.env("STEAM_COMPAT_DATA_PATH", &prefix_path)
            .env("STEAM_COMPAT_CLIENT_INSTALL_PATH", &steam_root);
        for (k, v) in extra_env {
            if proton_env_allowed(k) {
                cmd.env(k, v);
            } else {
                log::warn!(
                    "Proton launch '{}': dropping disallowed env var '{}' (allowed prefixes: {:?})",
                    game_id,
                    k,
                    PROTON_ENV_ALLOWLIST_PREFIXES
                );
            }
        }

        if let Some(parent) = std::path::Path::new(&exe_expanded).parent() {
            if parent.exists() {
                cmd.current_dir(parent);
            }
        }

        self.spawn_and_monitor(cmd, &proton_bin, game_id, app_handle, running, shared)
    }

    /// Common path for executable and Proton launches: spawn the child,
    /// pipe stdout/stderr, watch for exit.
    fn spawn_and_monitor(
        &self,
        mut cmd: Command,
        label: &str,
        game_id: &str,
        app_handle: tauri::AppHandle,
        running: &mut std::sync::MutexGuard<bool>,
        shared: Arc<SharedLauncherState>,
    ) -> Result<(), LauncherError> {
        // Put the spawned game in its own process group. When a wrapper
        // script or shell launcher forks the real game and exits, the
        // direct child's `wait()` returns immediately - but every member
        // of the original pgid is still alive. We use the pgid below to
        // keep the watcher thread blocked until the **whole tree** exits.
        sanitize_child_env(&mut cmd);
        let mut child = cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()
            .map_err(|e| {
                LauncherError::ProcessSpawnFailed(format!("Failed to launch '{}': {}", label, e))
            })?;

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        // The pgid equals the child's PID because `process_group(0)` makes
        // the child a process-group leader.
        let game_pgid = child.id();

        *self
            .current_process
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)? = Some(child);
        *self
            .current_game_id
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)? = Some(game_id.to_string());
        **running = true;

        shared.set_status_and_game(LauncherStatus::Playing, Some(game_id.to_string()));
        *self
            .game_started_at
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)? = Some(Instant::now());

        let _ = app_handle.emit(
            "game_started",
            GameStartedPayload {
                game_id: game_id.to_string(),
            },
        );
        log::info!("Game '{}' started: {}", game_id, label);

        if let Some(out) = stdout {
            let handle = app_handle.clone();
            let gid = game_id.to_string();
            std::thread::spawn(move || {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    log::info!("[{}] {}", gid, line);
                    let _ = handle.emit(
                        "game_log",
                        GameLogPayload {
                            stream: "stdout".into(),
                            line,
                        },
                    );
                }
            });
        }

        if let Some(err) = stderr {
            let handle = app_handle.clone();
            let gid = game_id.to_string();
            std::thread::spawn(move || {
                for line in BufReader::new(err).lines().map_while(Result::ok) {
                    log::warn!("[{}] {}", gid, line);
                    let _ = handle.emit(
                        "game_log",
                        GameLogPayload {
                            stream: "stderr".into(),
                            line,
                        },
                    );
                }
            });
        }

        let process_arc = Arc::clone(&self.current_process);
        let running_arc = Arc::clone(&self.game_running);
        let game_id_arc = Arc::clone(&self.current_game_id);
        let shared_arc = Arc::clone(&shared);
        let started_arc = Arc::clone(&self.game_started_at);
        let playtime_arc = Arc::clone(&self.playtime);
        let watched_arc = Arc::clone(&self.watched_pid);
        let process_group_arc = Arc::clone(&self.process_group);
        let stop_requested_arc = Arc::clone(&self.stop_requested);
        // Make the pgid visible to `stop()` / `kill_process_tree()` paths
        // by stashing it as the watched PID alongside the direct child, and
        // record it as the live process group so pause/resume can freeze
        // the whole tree instead of just the (possibly wrapper) child.
        *lock_or_recover(&watched_arc) = Some(game_pgid);
        *lock_or_recover(&process_group_arc) = Some(game_pgid);
        std::thread::spawn(move || {
            // Take the Child out of the mutex before waiting on it.
            // Holding `current_process` across `wait()` would block
            // `stop()` (which also locks `current_process` to call kill)
            // for the entire game session, defeating its purpose.
            let mut taken: Option<Child> = lock_or_recover(&process_arc).take();
            let exit_code = taken
                .as_mut()
                .and_then(|c| c.wait().ok())
                .and_then(|s| s.code());

            // The direct child has exited, but if it was a wrapper that
            // forked the real game, members of the pgrp are still alive.
            // Poll the pgrp until it's drained before flipping the
            // launcher back to "no game running". Two early-exit paths:
            //   * `stop()` flipped `stop_requested` - the user clicked
            //     Stop and is waiting on us. SIGKILL the pgrp and bail.
            //   * 60 s sanity cap - non-Steam runaways (Wine helper,
            //     orphaned daemon) shouldn't pin the launcher forever.
            let proc_src = crate::proc::LinuxProcSource;
            let mut waited_extra_secs: u64 = 0;
            const PGRP_DRAIN_TIMEOUT_SECS: u64 = 60;
            while crate::proc::process_group_alive(&proc_src, game_pgid) {
                if stop_requested_arc.load(std::sync::atomic::Ordering::SeqCst) {
                    log::info!(
                        "Pgrp {} drain interrupted by stop request - sending SIGKILL to tree",
                        game_pgid
                    );
                    super::kill_process_tree(game_pgid);
                    let _ = crate::util::signal_pgid(game_pgid, libc::SIGKILL);
                    break;
                }
                if waited_extra_secs == 0 {
                    log::info!(
                        "Direct child of pgid {} exited but pgrp still has live members - keeping game state until they exit",
                        game_pgid
                    );
                }
                std::thread::sleep(std::time::Duration::from_secs(1));
                waited_extra_secs += 1;
                if waited_extra_secs > PGRP_DRAIN_TIMEOUT_SECS {
                    log::warn!(
                        "Pgrp {} still alive after {}s - SIGKILL'ing tree and flipping back to menu",
                        game_pgid,
                        PGRP_DRAIN_TIMEOUT_SECS
                    );
                    super::kill_process_tree(game_pgid);
                    let _ = crate::util::signal_pgid(game_pgid, libc::SIGKILL);
                    break;
                }
            }

            let (gid, elapsed_secs) = finish_session(
                &app_handle,
                &shared_arc,
                &running_arc,
                &game_id_arc,
                &started_arc,
                &watched_arc,
                &process_group_arc,
                &playtime_arc,
                exit_code,
            );
            log::info!(
                "Game '{}' exited with code {:?} after {}s (extra pgrp wait {}s)",
                gid,
                exit_code,
                elapsed_secs,
                waited_extra_secs,
            );
            refocus_launcher_after_exit(&app_handle);
        });

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{duckstation_args, sanitize_child_env};
    use std::ffi::OsStr;
    use std::process::Command;

    // The launcher must not leak its own bundle/AppImage runtime vars into a
    // spawned game (root cause of the DuckStation `png_get_num_frames` crash).
    #[test]
    fn sanitize_child_env_removes_leaked_runtime_vars_and_keeps_others() {
        let mut cmd = Command::new("true");
        cmd.env("LD_LIBRARY_PATH", "/launcher/lib");
        cmd.env("LD_PRELOAD", "/launcher/shim.so");
        cmd.env("APPDIR", "/tmp/.mount_launcher");
        cmd.env("HOME", "/home/player");
        sanitize_child_env(&mut cmd);

        let removed: Vec<_> = cmd
            .get_envs()
            .filter(|(_, v)| v.is_none())
            .map(|(k, _)| k.to_owned())
            .collect();
        assert!(removed.contains(&OsStr::new("LD_LIBRARY_PATH").to_owned()));
        assert!(removed.contains(&OsStr::new("LD_PRELOAD").to_owned()));
        assert!(removed.contains(&OsStr::new("APPDIR").to_owned()));

        // Unrelated overrides are left untouched.
        let kept_home = cmd
            .get_envs()
            .any(|(k, v)| k == OsStr::new("HOME") && v == Some(OsStr::new("/home/player")));
        assert!(kept_home);
    }

    // LAUNCH-40: the disc path is appended after a `--` separator so paths with
    // spaces (or a leading dash) are parsed by DuckStation as the boot file.
    #[test]
    fn duckstation_args_places_disc_after_separator() {
        let defaults = ["-batch".to_string(), "-fullscreen".to_string()];
        let argv = duckstation_args(&defaults, "/media/games/Final Fantasy VII (Disc 1).cue");
        assert_eq!(
            argv,
            vec![
                "-batch".to_string(),
                "-fullscreen".to_string(),
                "--".to_string(),
                "/media/games/Final Fantasy VII (Disc 1).cue".to_string(),
            ]
        );
    }

    // LAUNCH-41: the separator is still emitted when no switches are configured,
    // and the disc remains the final argument.
    #[test]
    fn duckstation_args_emits_separator_with_empty_args() {
        let argv = duckstation_args(&[], "/games/disc.bin");
        assert_eq!(argv, vec!["--".to_string(), "/games/disc.bin".to_string()]);
    }
}
