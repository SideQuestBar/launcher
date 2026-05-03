use crate::config::{expand_tilde, RunnersConfig};
use crate::mqtt_state::SharedLauncherState;
use crate::playtime::PlaytimeStore;
use crate::types::{
    GameLogPayload, GameStartedPayload, GameStoppedPayload, Launcher, LauncherError, LauncherStatus,
};
use std::{
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::Instant,
};
use tauri::Emitter;

pub struct GameProcessManager {
    current_process: Arc<Mutex<Option<Child>>>,
    pub game_running: Arc<Mutex<bool>>,
    /// True while the game has been explicitly paused (SIGSTOP) by the launcher.
    game_paused: Arc<Mutex<bool>>,
    current_game_id: Arc<Mutex<Option<String>>>,
    /// PID of an externally-monitored process (Steam reaper or PCSX2) rather than a direct child.
    watched_pid: Arc<Mutex<Option<u32>>>,
    /// Wall-clock instant the current game entered the Playing state. Cleared on stop.
    game_started_at: Arc<Mutex<Option<Instant>>>,
    /// Persistent per-game playtime totals.
    playtime: Arc<PlaytimeStore>,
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
                if let Some(pid) = find_steam_reaper(&needle) {
                    reaper_pid = Some(pid);
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
            }

            if let Some(pid) = reaper_pid {
                log::info!("Steam reaper found for '{}': pid={}", gid, pid);
                *reaper_arc.lock().unwrap() = Some(pid);
                while process_exists(pid) {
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

    // Private helper threads the launch context through; a struct wrapper would
    // be more noise than the lint warns about.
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
                if let Some(pid) = find_process_by_cmdline(&needle) {
                    pcsx2_pid = Some(pid);
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
            }

            if let Some(pid) = pcsx2_pid {
                log::info!("Emulator process found for '{}': pid={}", gid, pid);
                *watched_arc.lock().unwrap() = Some(pid);
                while process_exists(pid) {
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

    fn spawn_and_monitor(
        &self,
        mut cmd: Command,
        label: &str,
        game_id: &str,
        app_handle: tauri::AppHandle,
        running: &mut std::sync::MutexGuard<bool>,
        shared: Arc<SharedLauncherState>,
    ) -> Result<(), LauncherError> {
        let mut child = cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                LauncherError::ProcessSpawnFailed(format!("Failed to launch '{}': {}", label, e))
            })?;

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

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
        std::thread::spawn(move || {
            let exit_code = {
                let mut lock = process_arc.lock().unwrap();
                lock.as_mut()
                    .and_then(|c| c.wait().ok())
                    .and_then(|s| s.code())
            };
            *process_arc.lock().unwrap() = None;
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
                "Game '{}' exited with code {:?} after {}s",
                gid,
                exit_code,
                elapsed_secs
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
            return Ok(());
        }
        drop(lock);

        // Steam game: kill the reaper and its entire process tree. We can't rely on
        // process groups because the reaper doesn't necessarily call setpgid(0,0).
        // Scanning /proc by PPid is reliable regardless of group setup.
        if let Some(pid) = *self
            .watched_pid
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)?
        {
            log::info!("Killing Steam game process tree rooted at pid={}", pid);
            kill_process_tree(pid);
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
fn kill_process_tree(root_pid: u32) {
    for child in find_children(root_pid) {
        kill_process_tree(child);
    }
    let _ = std::process::Command::new("kill")
        .args(["-9", &root_pid.to_string()])
        .output();
    log::debug!("kill -9 {}", root_pid);
}

/// Returns all direct children of `ppid` by scanning /proc/*/status.
fn find_children(ppid: u32) -> Vec<u32> {
    let mut children = vec![];
    for entry in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let pid: u32 = match entry.file_name().to_str().and_then(|s| s.parse().ok()) {
            Some(p) => p,
            None => continue,
        };
        if let Ok(status) = std::fs::read_to_string(format!("/proc/{}/status", pid)) {
            for line in status.lines() {
                if let Some(val) = line.strip_prefix("PPid:") {
                    if val.trim().parse::<u32>().ok() == Some(ppid) {
                        children.push(pid);
                    }
                    break;
                }
            }
        }
    }
    children
}

/// Scans /proc for any process whose cmdline contains `needle` as a substring.
fn find_process_by_cmdline(needle: &str) -> Option<u32> {
    let needle_bytes = needle.as_bytes();
    for entry in std::fs::read_dir("/proc").ok()?.flatten() {
        let fname = entry.file_name();
        let pid: u32 = match fname.to_str().and_then(|s| s.parse().ok()) {
            Some(p) => p,
            None => continue,
        };
        if let Ok(cmdline) = std::fs::read(format!("/proc/{}/cmdline", pid)) {
            if cmdline
                .windows(needle_bytes.len())
                .any(|w| w == needle_bytes)
            {
                return Some(pid);
            }
        }
    }
    None
}

/// Scans /proc for the Steam reaper process matching the given AppId needle.
/// The needle should be "AppId=NNNN" — the equals sign is part of the cmdline arg.
fn find_steam_reaper(needle: &str) -> Option<u32> {
    let needle_bytes = needle.as_bytes();
    for entry in std::fs::read_dir("/proc").ok()?.flatten() {
        let fname = entry.file_name();
        let pid: u32 = match fname.to_str().and_then(|s| s.parse().ok()) {
            Some(p) => p,
            None => continue, // skip non-numeric /proc entries (net, sys, tty, …)
        };
        if let Ok(cmdline) = std::fs::read(format!("/proc/{}/cmdline", pid)) {
            if cmdline.windows(6).any(|w| w == b"reaper")
                && cmdline
                    .windows(needle_bytes.len())
                    .any(|w| w == needle_bytes)
            {
                log::info!(
                    "Steam reaper matched: pid={} cmdline={}",
                    pid,
                    String::from_utf8_lossy(&cmdline).replace('\0', " ").trim()
                );
                return Some(pid);
            }
        }
    }
    None
}

fn process_exists(pid: u32) -> bool {
    std::path::Path::new(&format!("/proc/{}", pid)).exists()
}
