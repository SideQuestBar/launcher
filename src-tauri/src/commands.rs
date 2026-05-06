// SPDX-License-Identifier: GPL-3.0-or-later
use crate::config::UiConfig;
use crate::types::{Category, Game, LauncherError, LauncherStatus};
use crate::AppState;
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use tauri::State;

const DEFAULT_HELP_MD: &str = include_str!("../help.md");
const LICENSES_MD: &str = include_str!("../licenses.md");

#[tauri::command]
pub async fn get_games(state: State<'_, AppState>) -> Result<Vec<Game>, LauncherError> {
    Ok(state.games.clone())
}

#[tauri::command]
pub async fn get_categories(state: State<'_, AppState>) -> Result<Vec<Category>, LauncherError> {
    Ok(state.categories.clone())
}

#[tauri::command]
pub async fn get_controller_count(state: State<'_, AppState>) -> Result<usize, LauncherError> {
    let count = state
        .controller_count
        .lock()
        .map_err(|_| LauncherError::LockPoisoned)?;
    Ok(*count)
}

#[tauri::command]
pub async fn launch_game(
    id: String,
    app_handle: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<(), LauncherError> {
    let game = state
        .games
        .iter()
        .find(|g| g.id == id)
        .ok_or_else(|| LauncherError::GameNotFound(id.clone()))?;

    state.shared.set_status(LauncherStatus::Launching);

    state.game_process.launch(
        &game.launcher,
        &id,
        app_handle,
        state.shared.clone(),
        &state.runners,
    )
}

#[tauri::command]
pub async fn stop_game(state: State<'_, AppState>) -> Result<(), LauncherError> {
    state.shared.set_status(LauncherStatus::Exiting);
    state.game_process.stop()
}

/// Called reactively from the frontend whenever the selected game changes.
/// Updates shared MQTT state and triggers a publish. Also handles the Idle→Menu transition.
#[tauri::command]
pub async fn notify_selected_game(
    game_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<(), LauncherError> {
    let promote_to_menu = {
        let status = state
            .shared
            .launcher_status
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)?;
        *status == LauncherStatus::Idle && game_id.is_some()
    };

    if promote_to_menu {
        state
            .shared
            .set_status_and_game(LauncherStatus::Menu, game_id);
    } else {
        state.shared.set_current_game(game_id);
    }
    Ok(())
}

#[tauri::command]
pub async fn get_ui_config(state: State<'_, AppState>) -> Result<UiConfig, LauncherError> {
    Ok(state.ui_config.clone())
}

/// Returns the help markdown. Creates a default help.md in app data dir if absent.
#[tauri::command]
pub async fn get_help_content(state: State<'_, AppState>) -> Result<String, LauncherError> {
    let help_path = state.app_data_dir.join("help.md");
    if !help_path.exists() {
        std::fs::write(&help_path, DEFAULT_HELP_MD)?;
    }
    std::fs::read_to_string(&help_path).map_err(LauncherError::from)
}

/// Returns the bundled third-party licenses markdown.
#[tauri::command]
pub async fn get_licenses_content() -> Result<String, LauncherError> {
    Ok(LICENSES_MD.to_string())
}

/// Returns the current default-sink volume as a percentage (0–100).
///
/// Linux-only: depends on `pactl` (PulseAudio / PipeWire). On other
/// targets returns `LauncherError::UnsupportedPlatform`.
#[cfg(target_os = "linux")]
#[tauri::command]
pub async fn get_volume() -> Result<u32, LauncherError> {
    let output = std::process::Command::new("pactl")
        .args(["get-sink-volume", "@DEFAULT_SINK@"])
        .output()?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    // Output: "Volume: front-left: 65536 /  100% / 0.00 dB, ..."
    stdout
        .split_whitespace()
        .find(|s| s.ends_with('%'))
        .and_then(|s| s.trim_end_matches('%').parse::<u32>().ok())
        .ok_or_else(|| {
            LauncherError::Other(format!(
                "Failed to parse volume from pactl output: {}",
                stdout
            ))
        })
}

#[cfg(not(target_os = "linux"))]
#[tauri::command]
pub async fn get_volume() -> Result<u32, LauncherError> {
    Err(LauncherError::UnsupportedPlatform(
        "volume control requires PulseAudio/PipeWire (Linux-only)".into(),
    ))
}

/// Sets the default-sink volume to the given percentage (clamped 0–100).
///
/// Linux-only — see [`get_volume`].
#[cfg(target_os = "linux")]
#[tauri::command]
pub async fn set_volume(level: u32) -> Result<(), LauncherError> {
    let level = level.min(100);
    std::process::Command::new("pactl")
        .args(["set-sink-volume", "@DEFAULT_SINK@", &format!("{}%", level)])
        .status()
        .map(|_| ())
        .map_err(LauncherError::from)
}

#[cfg(not(target_os = "linux"))]
#[tauri::command]
pub async fn set_volume(_level: u32) -> Result<(), LauncherError> {
    Err(LauncherError::UnsupportedPlatform(
        "volume control requires PulseAudio/PipeWire (Linux-only)".into(),
    ))
}

/// Pauses the running game (SIGSTOP) and raises the launcher window.
/// The in-game menu overlay is shown on the frontend side after this returns.
#[tauri::command]
pub async fn open_ingame_menu(
    app_handle: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<(), LauncherError> {
    state.game_process.pause()?;
    state.shared.set_status(LauncherStatus::Overlay);
    crate::window_utils::focus_launcher(&app_handle);
    Ok(())
}

/// Called when the in-game menu is dismissed.
/// If `leave_game` is true the game is killed; otherwise it is resumed (SIGCONT)
/// and the game window is raised back to the foreground.
///
/// In both cases we also clear the `inGameIdlePromptActive` MQTT flag —
/// closing the menu always supersedes any in-flight idle prompt, and we
/// don't want stale `true` values lingering on the state topic after the
/// session has effectively moved on.
#[tauri::command]
pub async fn close_ingame_menu(
    leave_game: bool,
    state: State<'_, AppState>,
) -> Result<(), LauncherError> {
    state.shared.set_in_game_idle_prompt_active(false);
    if leave_game {
        state.shared.set_status(LauncherStatus::Exiting);
        state.game_process.stop()
    } else {
        state.shared.set_status(LauncherStatus::Playing);
        state.game_process.resume()
    }
}

/// Called from the frontend when the launch countdown begins for a game.
#[tauri::command]
pub async fn notify_pre_launching(
    game_id: String,
    state: State<'_, AppState>,
) -> Result<(), LauncherError> {
    state
        .shared
        .set_status_and_game(LauncherStatus::PreLaunching, Some(game_id));
    Ok(())
}

/// Called from the frontend when the launch countdown is cancelled.
#[tauri::command]
pub async fn cancel_pre_launching(state: State<'_, AppState>) -> Result<(), LauncherError> {
    state.shared.set_status(LauncherStatus::Menu);
    Ok(())
}

/// Called from the frontend whenever the idle slideshow is shown or dismissed.
/// The flag is exposed on the MQTT state topic so external dashboards can
/// distinguish "launcher is idle on the menu" from "screensaver is playing".
#[tauri::command]
pub async fn notify_slideshow_active(
    active: bool,
    state: State<'_, AppState>,
) -> Result<(), LauncherError> {
    state.shared.set_slideshow_active(active);
    Ok(())
}

/// Called from the frontend when the in-game idle timer expires while a game
/// is running. Pauses the game, raises the launcher window, and flips the
/// MQTT-visible `inGameIdlePromptActive` flag. The frontend then renders the
/// auto-close countdown overlay.
#[tauri::command]
pub async fn trigger_ingame_idle_prompt(
    app_handle: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<(), LauncherError> {
    state.game_process.pause()?;
    state.shared.set_status(LauncherStatus::Overlay);
    state.shared.set_in_game_idle_prompt_active(true);
    crate::window_utils::focus_launcher(&app_handle);
    Ok(())
}

/// Called from the frontend when the in-game idle prompt is resolved.
///
/// * `close_game = true` → kill the running game (auto-close countdown
///    fired, or user picked "Close Game").
/// * `close_game = false`, `resume = true` → SIGCONT the game and raise its
///    window. This is the standard "Return to Game" path.
/// * `close_game = false`, `resume = false` → game stays paused. Used when
///    the idle prompt fired with the in-game menu already up: resuming
///    would throw the user into the game when they really wanted to land
///    back on the (still paused) menu.
///
/// In every case the MQTT `inGameIdlePromptActive` flag is cleared.
#[tauri::command]
pub async fn resolve_ingame_idle_prompt(
    close_game: bool,
    resume: bool,
    state: State<'_, AppState>,
) -> Result<(), LauncherError> {
    state.shared.set_in_game_idle_prompt_active(false);
    if close_game {
        state.shared.set_status(LauncherStatus::Exiting);
        state.game_process.stop()
    } else if resume {
        state.shared.set_status(LauncherStatus::Playing);
        state.game_process.resume()
    } else {
        // Stay paused — the in-game menu owns the pause. Just clear the
        // overlay-vs-menu distinction by leaving the status at `Overlay`
        // so MQTT subscribers know the launcher is still in front.
        state.shared.set_status(LauncherStatus::Overlay);
        Ok(())
    }
}

/// Returns the persisted per-game playtime totals (in seconds) keyed by game id.
#[tauri::command]
pub async fn get_playtimes(
    state: State<'_, AppState>,
) -> Result<HashMap<String, u64>, LauncherError> {
    Ok(state.playtime.all())
}

/// Returns the current runtime value of the vibration-enabled flag.
///
/// The flag is initialised from `controller.vibration` in `config.yaml`
/// at startup; the frontend overrides on mount with the user's
/// localStorage-persisted choice via `set_vibration_enabled`.
#[tauri::command]
pub async fn get_vibration_enabled(state: State<'_, AppState>) -> Result<bool, LauncherError> {
    Ok(state.vibration_enabled.load(Ordering::Relaxed))
}

/// Toggle the controller-vibration flag at runtime. Read by the
/// controller thread on every nav event before issuing a rumble.
#[tauri::command]
pub async fn set_vibration_enabled(
    enabled: bool,
    state: State<'_, AppState>,
) -> Result<(), LauncherError> {
    state.vibration_enabled.store(enabled, Ordering::Relaxed);
    log::info!("Vibration {}", if enabled { "enabled" } else { "disabled" });
    Ok(())
}

/// Apply lock-state side effects on the backend.
///
/// On `locked = true`: if a game is running, send SIGSTOP to freeze it,
/// raise the launcher window above whatever is on screen, and flip the
/// launcher status to `Overlay` so the MQTT state reflects "launcher is
/// in front of a paused game". On `locked = false`: SIGCONT the game and
/// hand focus back to its window.
///
/// Idempotent — calling with the same value the launcher already has
/// returns `Ok(())` without doing extra work. The frontend mirrors the
/// flag into the store via `setLocked` either way; this command is only
/// concerned with the OS-level side effects.
#[tauri::command]
pub async fn apply_lock(
    locked: bool,
    app_handle: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<(), LauncherError> {
    if !state.game_process.is_running() {
        // No game to pause. The frontend's LockOverlay still covers the
        // screen; nothing else to do.
        return Ok(());
    }

    if locked {
        // Pause the game (idempotent — pause() checks the existing flag).
        if !state.game_process.is_paused() {
            state.game_process.pause()?;
        }
        state.shared.set_status(LauncherStatus::Overlay);
        crate::window_utils::focus_launcher(&app_handle);
    } else {
        // Resume only if we paused it as part of the lock. If the user
        // had the in-game menu up at the moment lock fired, the game is
        // still paused for that reason and we leave it that way — the
        // menu's own resume path will SIGCONT.
        if state.game_process.is_paused() {
            state.shared.set_status(LauncherStatus::Playing);
            state.game_process.resume()?;
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
#[tauri::command]
pub async fn system_shutdown() -> Result<(), LauncherError> {
    std::process::Command::new("systemctl")
        .arg("poweroff")
        .spawn()
        .map(|_| ())
        .map_err(LauncherError::from)
}

#[cfg(not(target_os = "linux"))]
#[tauri::command]
pub async fn system_shutdown() -> Result<(), LauncherError> {
    Err(LauncherError::UnsupportedPlatform(
        "system shutdown requires systemd (Linux-only)".into(),
    ))
}

#[cfg(target_os = "linux")]
#[tauri::command]
pub async fn system_restart() -> Result<(), LauncherError> {
    std::process::Command::new("systemctl")
        .arg("reboot")
        .spawn()
        .map(|_| ())
        .map_err(LauncherError::from)
}

#[cfg(not(target_os = "linux"))]
#[tauri::command]
pub async fn system_restart() -> Result<(), LauncherError> {
    Err(LauncherError::UnsupportedPlatform(
        "system restart requires systemd (Linux-only)".into(),
    ))
}

/// Restart the launcher process itself (in-process Tauri restart). This is
/// distinct from `system_restart`, which reboots the whole machine.
#[tauri::command]
#[allow(unreachable_code)]
pub async fn restart_launcher(app_handle: tauri::AppHandle) -> Result<(), LauncherError> {
    log::info!("restart_launcher requested");
    // `AppHandle::restart()` returns `!` in Tauri 2; the trailing `Ok(())`
    // keeps the function signature legitimate even though it's never reached.
    app_handle.restart();
    Ok(())
}
