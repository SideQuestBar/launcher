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
//! the `pub(super)` visibility set in [`super::mod`]; that's intentional —
//! every launcher needs to take the exact same five locks (current_process,
//! current_game_id, game_running, game_started_at, watched_pid), and an
//! abstraction over them would be more noise than the four direct call sites
//! save.

use super::GameProcessManager;
use crate::config::{expand_tilde, RunnersConfig};
use crate::mqtt_state::SharedLauncherState;
use crate::types::{
    GameLogPayload, GameStartedPayload, GameStoppedPayload, Launcher, LauncherError, LauncherStatus,
};
use std::{
    io::{BufRead, BufReader},
    os::unix::process::CommandExt,
    process::{Command, Stdio},
    sync::Arc,
    time::Instant,
};
use tauri::Emitter;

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

    fn launch_steam(
        &self,
        app_id: u64,
        game_id: &str,
        app_handle: tauri::AppHandle,
        running: &mut std::sync::MutexGuard<bool>,
        shared: Arc<SharedLauncherState>,
    ) -> Result<(), LauncherError> {
        let url = format!("steam://rungameid/{}", app_id);
        Command::new("xdg-open")
            .arg(&url)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| {
                LauncherError::ProcessSpawnFailed(format!("Failed to open Steam URL: {}", e))
            })?;

        log::info!("Steam game '{}' opened via {}", game_id, url);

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
        let reaper_arc = Arc::clone(&self.watched_pid);
        let shared_arc = Arc::clone(&shared);
        let started_arc = Arc::clone(&self.game_started_at);
        let playtime_arc = Arc::clone(&self.playtime);
        let needle = format!("AppId={}", app_id);
        let gid = game_id.to_string();

        std::thread::spawn(move || {
            // Wait for Steam to launch the reaper process (up to 15s, 500ms intervals)
            let mut reaper_pid: Option<u32> = None;
            for _ in 0..30 {
                if let Some(pid) =
                    crate::proc::find_steam_reaper(&crate::proc::LinuxProcSource, &needle)
                {
                    reaper_pid = Some(pid);
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
            }

            if let Some(pid) = reaper_pid {
                log::info!("Steam reaper found for '{}': pid={}", gid, pid);
                *reaper_arc.lock().unwrap() = Some(pid);
                while crate::proc::process_exists(&crate::proc::LinuxProcSource, pid) {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                }
                log::info!("Steam reaper for '{}' (pid={}) exited", gid, pid);
                *reaper_arc.lock().unwrap() = None;
            } else {
                log::warn!(
                    "Steam reaper for '{}' (needle='{}') not found within 15s; treating as stopped",
                    gid,
                    needle
                );
            }

            let elapsed_secs = started_arc
                .lock()
                .ok()
                .and_then(|mut s| s.take())
                .map(|i| i.elapsed().as_secs())
                .unwrap_or(0);
            let gid_final = game_id_arc.lock().unwrap().take().unwrap_or_default();
            if !gid_final.is_empty() && elapsed_secs > 0 {
                playtime_arc.add(&gid_final, elapsed_secs);
            }
            *running_arc.lock().unwrap() = false;

            shared_arc.set_status_and_game(LauncherStatus::Menu, None);

            log::info!("Steam game '{}' stopped after {}s", gid_final, elapsed_secs);
            let _ = app_handle.emit(
                "game_stopped",
                GameStoppedPayload {
                    game_id: gid_final,
                    exit_code: None,
                },
            );

            std::thread::sleep(std::time::Duration::from_millis(200));
            crate::window_utils::focus_launcher(&app_handle);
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
        // Spawn the process but don't monitor the direct child — emulators launched via AppImage
        // may re-fork internally, causing the spawned wrapper to exit immediately while the real
        // emulator keeps running. Instead we scan /proc for the process that has iso_path in its
        // cmdline, mirroring how the Steam launcher watches the reaper.
        let mut child = cmd
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| {
                LauncherError::ProcessSpawnFailed(format!("Failed to launch '{}': {}", label, e))
            })?;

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
        let shared_arc = Arc::clone(&shared);
        let started_arc = Arc::clone(&self.game_started_at);
        let playtime_arc = Arc::clone(&self.playtime);
        let needle = iso_path.to_string();
        let gid = game_id.to_string();

        std::thread::spawn(move || {
            // Wait for a PCSX2 process with the ISO path in its cmdline (up to 15s, 500ms intervals).
            let mut pcsx2_pid: Option<u32> = None;
            for _ in 0..30 {
                if let Some(pid) =
                    crate::proc::find_process_by_cmdline(&crate::proc::LinuxProcSource, &needle)
                {
                    pcsx2_pid = Some(pid);
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
            }

            if let Some(pid) = pcsx2_pid {
                log::info!("Emulator process found for '{}': pid={}", gid, pid);
                *watched_arc.lock().unwrap() = Some(pid);
                while crate::proc::process_exists(&crate::proc::LinuxProcSource, pid) {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                }
                log::info!("Emulator process for '{}' (pid={}) exited", gid, pid);
                *watched_arc.lock().unwrap() = None;
            } else {
                log::warn!(
                    "Emulator process for '{}' (iso='{}') not found within 15s; treating as stopped",
                    gid, needle
                );
            }

            let elapsed_secs = started_arc
                .lock()
                .ok()
                .and_then(|mut s| s.take())
                .map(|i| i.elapsed().as_secs())
                .unwrap_or(0);
            let gid_final = game_id_arc.lock().unwrap().take().unwrap_or_default();
            if !gid_final.is_empty() && elapsed_secs > 0 {
                playtime_arc.add(&gid_final, elapsed_secs);
            }
            *running_arc.lock().unwrap() = false;

            shared_arc.set_status_and_game(LauncherStatus::Menu, None);

            log::info!("Game '{}' stopped after {}s", gid_final, elapsed_secs);
            let _ = app_handle.emit(
                "game_stopped",
                GameStoppedPayload {
                    game_id: gid_final,
                    exit_code: None,
                },
            );

            std::thread::sleep(std::time::Duration::from_millis(200));
            crate::window_utils::focus_launcher(&app_handle);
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
            cmd.env(k, v);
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
        // direct child's `wait()` returns immediately — but every member
        // of the original pgid is still alive. We use the pgid below to
        // keep the watcher thread blocked until the **whole tree** exits.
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
        let _ = running; // release MutexGuard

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
        // Make the pgid visible to `stop()` / `kill_process_tree()` paths
        // by stashing it as the watched PID alongside the direct child.
        if let Ok(mut watched) = watched_arc.lock() {
            *watched = Some(game_pgid);
        }
        std::thread::spawn(move || {
            let exit_code = {
                let mut lock = process_arc.lock().unwrap();
                lock.as_mut()
                    .and_then(|c| c.wait().ok())
                    .and_then(|s| s.code())
            };
            *process_arc.lock().unwrap() = None;

            // The direct child has exited, but if it was a wrapper that
            // forked the real game, members of the pgrp are still alive.
            // Poll the pgrp until it's drained before flipping the
            // launcher back to "no game running".
            let proc_src = crate::proc::LinuxProcSource;
            let mut waited_extra_secs: u64 = 0;
            while crate::proc::process_group_alive(&proc_src, game_pgid) {
                if waited_extra_secs == 0 {
                    log::info!(
                        "Direct child of pgid {} exited but pgrp still has live members — keeping game state until they exit",
                        game_pgid
                    );
                }
                std::thread::sleep(std::time::Duration::from_secs(1));
                waited_extra_secs += 1;
                // Sanity-cap so a runaway daemon (e.g. Steam helper that
                // never exits) doesn't pin the launcher to "playing"
                // forever. After 10 minutes we give up on the pgrp and
                // declare the game gone.
                if waited_extra_secs > 600 {
                    log::warn!(
                        "Pgrp {} still alive after 10min — giving up and flipping back to menu",
                        game_pgid
                    );
                    break;
                }
            }

            if let Ok(mut watched) = watched_arc.lock() {
                *watched = None;
            }

            let elapsed_secs = started_arc
                .lock()
                .ok()
                .and_then(|mut s| s.take())
                .map(|i| i.elapsed().as_secs())
                .unwrap_or(0);
            let gid = game_id_arc.lock().unwrap().take().unwrap_or_default();
            if !gid.is_empty() && elapsed_secs > 0 {
                playtime_arc.add(&gid, elapsed_secs);
            }
            *running_arc.lock().unwrap() = false;

            shared_arc.set_status_and_game(LauncherStatus::Menu, None);

            log::info!(
                "Game '{}' exited with code {:?} after {}s (extra pgrp wait {}s)",
                gid,
                exit_code,
                elapsed_secs,
                waited_extra_secs,
            );
            let _ = app_handle.emit(
                "game_stopped",
                GameStoppedPayload {
                    game_id: gid,
                    exit_code,
                },
            );

            std::thread::sleep(std::time::Duration::from_millis(200));
            crate::window_utils::focus_launcher(&app_handle);
        });

        Ok(())
    }
}
