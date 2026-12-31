// SPDX-License-Identifier: GPL-3.0-or-later
use crate::config::UiConfig;
use crate::game_process::{GameProcessManager, LaunchRequest};
use crate::mqtt_state::SharedLauncherState;
use crate::types::{
    Category, Game, LauncherError, LauncherStatus, LockChangedPayload,
    LockedCategoryChangedPayload, OnlyGameChangedPayload,
};
use crate::util::lock_or_recover;
use crate::AppState;
use serde_json::json;
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::Mutex;
use std::time::Instant;
use tauri::{Emitter, State};

const DEFAULT_HELP_MD: &str = include_str!("../help.md");
const LICENSES_JSON: &str = include_str!("../licenses.json");

/// Validates an i18n locale code against the launcher's supported set so a
/// caller can't ask `get_help_content` to read `help-../etc/passwd.md`.
/// Returns the canonicalised locale (lower-case, ASCII), or `None` for
/// anything that isn't a two-letter alphabetic identifier we recognise.
fn normalise_locale(locale: &str) -> Option<String> {
    let lower = locale.trim().to_ascii_lowercase();
    // The launcher ships en / de / fr today; accept any two-letter ASCII
    // code so future locales work without a backend change, but reject
    // anything that could be a path or contain separators.
    if lower.len() == 2 && lower.chars().all(|c| c.is_ascii_lowercase()) {
        Some(lower)
    } else {
        None
    }
}

/// Runs `f` on a blocking worker thread instead of an async runtime worker.
/// Used by the commands that do real filesystem work or wait on a
/// subprocess - the async pool is small, and a hung `pactl` or a stalled
/// read would otherwise take a worker out of circulation for every other
/// command.
async fn blocking<T, F>(f: F) -> Result<T, LauncherError>
where
    F: FnOnce() -> Result<T, LauncherError> + Send + 'static,
    T: Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| LauncherError::Other(format!("background task failed: {e}")))?
}

#[tauri::command]
pub async fn get_games(state: State<'_, AppState>) -> Result<Vec<Game>, LauncherError> {
    Ok(state.library.snapshot().games.clone())
}

#[tauri::command]
pub async fn get_categories(state: State<'_, AppState>) -> Result<Vec<Category>, LauncherError> {
    Ok(state.library.snapshot().categories.clone())
}

#[tauri::command]
pub async fn get_controller_count(state: State<'_, AppState>) -> Result<usize, LauncherError> {
    Ok(state.controller_count.load(Ordering::Relaxed))
}

/// Status to publish after a failed `Launching` / `Exiting` transition.
///
/// The transitional status is set optimistically *before* the operation, so
/// an error - a bad executable path, an `AlreadyRunning` rejection, a kill
/// that fails - would otherwise leave MQTT subscribers looking at
/// `launching` / `exiting` forever. A live process means the launcher is
/// still in the session it was already in; otherwise it is back on the menu.
fn status_after_failed_transition(game_running: bool, game_paused: bool) -> LauncherStatus {
    match (game_running, game_paused) {
        (false, _) => LauncherStatus::Menu,
        (true, false) => LauncherStatus::Playing,
        (true, true) => LauncherStatus::Overlay,
    }
}

/// Publishes where the launcher is after such a transition, asked for on the
/// screen or over MQTT.
pub(crate) fn roll_back_status(shared: &SharedLauncherState, game_process: &GameProcessManager) {
    let running = game_process.is_running();
    if !running && game_process.is_running_or_launching() {
        // Refused because of another launch, which goes on.
        shared.set_status(LauncherStatus::Launching);
        return;
    }
    match status_after_failed_transition(running, game_process.is_paused()) {
        LauncherStatus::Menu => shared.set_status(LauncherStatus::Menu),
        // A game survived the failed transition - re-point the published
        // game id at the process that is actually running, not at whatever
        // the frontend had selected when it asked for the launch.
        status => shared.set_status_and_game(status, game_process.current_game_id_snapshot()),
    }
}

/// The moment of a launch from the launcher's screen, which starts nothing while
/// it is locked. A lock that comes after it freezes the game.
fn launch_moment(shared: &SharedLauncherState) -> Result<Instant, LauncherError> {
    let now = Instant::now();
    if *lock_or_recover(&shared.locked) {
        return Err(LauncherError::Cancelled);
    }
    Ok(now)
}

/// The launch option at `option` of game `id`, when it is there and may be
/// started.
fn launchable(
    state: &AppState,
    app_handle: &tauri::AppHandle,
    id: &str,
    option: Option<usize>,
) -> Result<crate::types::LaunchOption, LauncherError> {
    let launch_option = find_option(&state.library.snapshot().games, id, option)?.clone();
    if crate::remote::is_preview(state, id)
        && !crate::remote::players(app_handle).is_some_and(|p| p.may_preview(id))
    {
        return Err(LauncherError::Other(format!(
            "'{id}' is a preview for admins - sign in to play it"
        )));
    }
    Ok(launch_option)
}

/// Launches game `id` with its launch option at `option` (0-based; the
/// first option when omitted).
#[tauri::command]
pub async fn launch_game(
    id: String,
    option: Option<usize>,
    app_handle: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<(), LauncherError> {
    let (asked_at, launch_option) = launch_moment(&state.shared)
        .and_then(|now| Ok((now, launchable(&state, &app_handle, &id, option)?)))
        // The page's countdown has set a status of its own.
        .inspect_err(|_| roll_back_status(&state.shared, &state.game_process))?;
    state.shared.set_status(LauncherStatus::Launching);

    let launched = {
        let game_process = std::sync::Arc::clone(&state.game_process);
        let shared = state.shared.clone();
        let runners = state.runners.clone();
        let request = LaunchRequest {
            game_id: id.clone(),
            option,
            launch_option,
            asked_at,
        };
        blocking(move || {
            crate::launch::start(&app_handle, &game_process, &shared, &runners, &request)
        })
        .await
    };

    launched.inspect_err(|e| {
        log::warn!("launch_game '{id}' failed: {e}");
        roll_back_status(&state.shared, &state.game_process);
    })
}

/// The player features as the frontend sees them.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerSnapshot {
    enabled: bool,
    idle_sign_out_secs: u32,
    /// Personal-save launch options are usable (`cloudSaves`); the picker
    /// hides them otherwise.
    personal_saves: bool,
    #[serde(flatten)]
    state: crate::remote::player::PlayerEvent,
}

fn players(
    app: &tauri::AppHandle,
) -> Result<std::sync::Arc<crate::remote::player::Players>, LauncherError> {
    crate::remote::players(app)
        .ok_or_else(|| LauncherError::Player("player sign-in is not enabled".into()))
}

/// One period of a platform leaderboard (a launch option's `leaderboard`):
/// `period` is `day`, `month`, `year` or `all`; `None` = its first enabled
/// period. The platform's JSON is passed through as is. Needs player sign-in.
#[tauri::command]
pub async fn get_leaderboard(
    id: String,
    period: Option<String>,
    app_handle: tauri::AppHandle,
) -> Result<serde_json::Value, LauncherError> {
    if !crate::games::is_leaderboard_id(&id) {
        return Err(LauncherError::Other(format!(
            "invalid leaderboard id '{id}'"
        )));
    }
    if let Some(p) = period
        .as_deref()
        .filter(|p| !crate::remote::game_api::PERIODS.contains(p))
    {
        return Err(LauncherError::Other(format!(
            "unknown leaderboard period '{p}'"
        )));
    }
    let p = players(&app_handle)?;
    blocking(move || p.leaderboard(&id, period.as_deref())).await
}

/// Called by the page once it listens to everything: a lock, a restriction or
/// a game started over MQTT while it was loading would otherwise be lost on it.
#[tauri::command]
pub async fn page_ready(
    app_handle: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<(), LauncherError> {
    repeat_events(&state.shared, &state.game_process, &|event, payload| {
        let _ = app_handle.emit(event, payload);
    });
    Ok(())
}

/// Emits the events that led to the current state again. Each while its value
/// is locked, so that the event of a change comes after it.
fn repeat_events(
    shared: &SharedLauncherState,
    game_process: &GameProcessManager,
    emit: &dyn Fn(&str, serde_json::Value),
) {
    game_process.with_running_game(|game| emit("game_started", json!(game)));
    let locked = lock_or_recover(&shared.locked);
    if *locked {
        emit("lock_changed", json!(LockChangedPayload { locked: true }));
    }
    drop(locked);
    let only_game_id = lock_or_recover(&shared.only_game_id);
    if only_game_id.is_some() {
        let only_game_id = only_game_id.clone();
        emit(
            "only_game_changed",
            json!(OnlyGameChangedPayload { only_game_id }),
        );
    }
    drop(only_game_id);
    let locked_category_id = lock_or_recover(&shared.locked_category_id);
    if locked_category_id.is_some() {
        let locked_category_id = locked_category_id.clone();
        emit(
            "locked_category_changed",
            json!(LockedCategoryChangedPayload { locked_category_id }),
        );
    }
}

/// The page's sign of life, every few seconds and whenever what it shows
/// changes (`webview_watchdog.rs`). `activity` describes that, for the report
/// of a crash.
#[tauri::command]
pub fn ui_heartbeat(
    health: State<'_, std::sync::Arc<crate::webview_watchdog::WebviewHealth>>,
    activity: Option<String>,
) {
    health.beat();
    if let Some(activity) = activity {
        health.note_activity(&activity);
    }
}

#[tauri::command]
pub async fn get_player_state(
    app_handle: tauri::AppHandle,
) -> Result<PlayerSnapshot, LauncherError> {
    Ok(match crate::remote::players(&app_handle) {
        Some(p) => PlayerSnapshot {
            enabled: true,
            idle_sign_out_secs: p.config().idle_sign_out_secs,
            personal_saves: p.config().cloud_saves,
            state: p.state(),
        },
        None => PlayerSnapshot {
            enabled: false,
            idle_sign_out_secs: 0,
            personal_saves: false,
            state: crate::remote::player::PlayerEvent {
                player: None,
                favorites: Vec::new(),
                saves: Vec::new(),
                stats: None,
                previews: Vec::new(),
                reason: None,
            },
        },
    })
}

#[tauri::command]
pub async fn player_login_start(
    app_handle: tauri::AppHandle,
) -> Result<crate::remote::player::LoginStart, LauncherError> {
    let p = players(&app_handle)?;
    blocking(move || p.login_start()).await
}

/// Polls a QR login; `approved` means the player is now signed in (the
/// `player_changed` event carries who).
#[tauri::command]
pub async fn player_login_poll(
    id: String,
    app_handle: tauri::AppHandle,
) -> Result<String, LauncherError> {
    let p = players(&app_handle)?;
    blocking(move || p.login_poll(&id).map(String::from)).await
}

/// `reason`: `user` (the player chose to) or `idle`.
#[tauri::command]
pub async fn player_sign_out(
    reason: String,
    app_handle: tauri::AppHandle,
) -> Result<(), LauncherError> {
    if !matches!(reason.as_str(), "user" | "idle") {
        return Err(LauncherError::Other(format!(
            "unknown sign-out reason '{reason}'"
        )));
    }
    players(&app_handle)?.sign_out(&reason);
    Ok(())
}

/// The easter egg was found by entering its code. Not called when an admin
/// opens it with MQTT `cmd/easter_egg`.
#[tauri::command]
pub async fn easter_egg_found(app_handle: tauri::AppHandle) -> Result<(), LauncherError> {
    let Some(p) = crate::remote::players(&app_handle) else {
        return Ok(());
    };
    blocking(move || {
        p.easter_egg_found();
        Ok(())
    })
    .await
}

/// What the frontend counted on its screens since it last said so
/// (`src/lib/usage.ts`). `urgent`: written down before this returns, because
/// the launcher is about to restart or shut down. Goes nowhere without remote
/// management.
#[tauri::command]
pub async fn usage_count(
    counts: Vec<crate::remote::usage::UsageCount>,
    urgent: Option<bool>,
    app_handle: tauri::AppHandle,
) -> Result<(), LauncherError> {
    let Some(usage) = crate::remote::usage(&app_handle) else {
        return Ok(());
    };
    blocking(move || {
        usage.add_all(&counts);
        if urgent.unwrap_or(false) {
            usage.save();
        }
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn player_toggle_favorite(
    game_id: String,
    app_handle: tauri::AppHandle,
) -> Result<Vec<String>, LauncherError> {
    let p = players(&app_handle)?;
    blocking(move || p.toggle_favorite(&game_id)).await
}

fn find_option<'a>(
    games: &'a [Game],
    id: &str,
    option: Option<usize>,
) -> Result<&'a crate::types::LaunchOption, LauncherError> {
    let game = games
        .iter()
        .find(|g| g.id == id)
        .ok_or_else(|| LauncherError::GameNotFound(id.to_string()))?;
    game.launch_option(option).ok_or_else(|| {
        LauncherError::LaunchOptionNotFound(format!(
            "game '{id}' has {} launch option(s), requested index {}",
            game.launch_options.len(),
            option.unwrap_or(0)
        ))
    })
}

/// Stops the running game, if there is one. See
/// [`crate::mqtt::close_game_with_status`] for why the `Exiting` transition
/// is conditional.
fn stop_running_game(state: &AppState, caller: &str) -> Result<(), LauncherError> {
    crate::mqtt::close_game(&state.shared, &state.game_process)
        .map(|_| ())
        .inspect_err(|e| log::warn!("{caller}: stopping the game failed: {e}"))
}

#[tauri::command]
pub async fn stop_game(state: State<'_, AppState>) -> Result<(), LauncherError> {
    stop_running_game(&state, "stop_game")
}

/// Closes the running game and starts it again the way it was started: same
/// launch option, same memory card. `game_stopped` (`restarting`) follows,
/// then `game_started` or `game_restart_failed`. An error, with the game left
/// alone, when its launch option isn't `restartable`.
#[tauri::command]
pub async fn restart_game(state: State<'_, AppState>) -> Result<(), LauncherError> {
    state.shared.set_in_game_idle_prompt_active(false);
    crate::mqtt::close_game_with_status(&state.shared, state.game_process.is_running(), || {
        state.game_process.restart()
    })
    .map(|_| ())
    .inspect_err(|e| log::warn!("restart_game: {e}"))
}

/// Called reactively from the frontend whenever the selected game changes.
/// Updates shared MQTT state and triggers a publish; the Idle→Menu
/// promotion happens inside [`SharedLauncherState::select_game`] under a
/// single status-lock acquisition.
#[tauri::command]
pub async fn notify_selected_game(
    game_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<(), LauncherError> {
    state.shared.select_game(game_id);
    Ok(())
}

#[tauri::command]
pub async fn get_ui_config(state: State<'_, AppState>) -> Result<UiConfig, LauncherError> {
    Ok(state.ui_config.clone())
}

/// Returns the help markdown for the requested locale.
///
/// Lookup order:
/// 1. `<appDataDir>/help-<locale>.md` if `locale` is a known two-letter
///    code (e.g. `de` → `help-de.md`, `fr` → `help-fr.md`).
/// 2. `<appDataDir>/help.md` - the default. Created from the bundled
///    template on first run.
///
/// `locale = None` or `locale = Some("en")` go straight to the default
/// file. Unknown / malformed locales also fall through to the default
/// rather than erroring so a frontend bug doesn't make help disappear.
///
/// The filesystem work runs on a blocking worker: this is an `async`
/// command, and a stalled read (network home directory, spun-down disk)
/// would otherwise park one of the async runtime's few worker threads.
#[tauri::command]
pub async fn get_help_content(
    locale: Option<String>,
    state: State<'_, AppState>,
) -> Result<String, LauncherError> {
    let app_data_dir = state.app_data_dir.clone();
    let locale = locale.as_deref().and_then(normalise_locale);
    blocking(move || read_help_content(&app_data_dir, locale.as_deref())).await
}

fn read_help_content(
    app_data_dir: &std::path::Path,
    locale: Option<&str>,
) -> Result<String, LauncherError> {
    let default_path = app_data_dir.join("help.md");
    if !default_path.exists() {
        std::fs::write(&default_path, DEFAULT_HELP_MD)?;
    }

    if let Some(loc) = locale {
        if loc != "en" {
            let localised = app_data_dir.join(format!("help-{loc}.md"));
            if localised.exists() {
                return std::fs::read_to_string(&localised).map_err(LauncherError::from);
            }
        }
    }

    std::fs::read_to_string(&default_path).map_err(LauncherError::from)
}

/// Returns the bundled third-party licenses payload as a JSON string.
/// The frontend parses this into a typed `LicensesData` and renders the
/// tables itself so the table headers can be localised through the i18n
/// dictionary rather than baked into a markdown file.
#[tauri::command]
pub async fn get_licenses_content() -> Result<String, LauncherError> {
    Ok(LICENSES_JSON.to_string())
}

/// Returns the current default-sink volume as a percentage (0-100).
/// Depends on `pactl` (PulseAudio / PipeWire); see [`crate::audio`].
#[tauri::command]
pub async fn get_volume() -> Result<u32, LauncherError> {
    blocking(crate::audio::get_sink_volume).await
}

/// Sets the default-sink volume to the given percentage (clamped 0-100).
#[tauri::command]
pub async fn set_volume(level: u32) -> Result<(), LauncherError> {
    blocking(move || crate::audio::set_sink_volume(level)).await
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
/// In both cases we also clear the `inGameIdlePromptActive` MQTT flag -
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
        stop_running_game(&state, "close_ingame_menu")
    } else {
        resume_game(&state, "close_ingame_menu")
    }
}

fn resume_game(state: &AppState, caller: &str) -> Result<(), LauncherError> {
    // Not between the check and the pause of `freeze_started_game`.
    let _game = lock_or_recover(&state.paused_by_lock);
    state.shared.set_status(LauncherStatus::Playing);
    state.game_process.resume().inspect_err(|e| {
        log::warn!("{caller}: resuming the game failed: {e}");
        roll_back_status(&state.shared, &state.game_process);
    })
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
        stop_running_game(&state, "resolve_ingame_idle_prompt")
    } else if resume {
        resume_game(&state, "resolve_ingame_idle_prompt")
    } else {
        // Stay paused - the in-game menu owns the pause. Just clear the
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

/// Temporarily suppress controller rumble for views that handle their own
/// input (the easter-egg overlay). Orthogonal to `vibration_enabled` -
/// suppression takes precedence while set, but the user's persisted
/// preference is preserved across the toggle.
#[tauri::command]
pub async fn set_vibration_suppressed(
    suppressed: bool,
    state: State<'_, AppState>,
) -> Result<(), LauncherError> {
    state
        .vibration_suppressed
        .store(suppressed, Ordering::Relaxed);
    log::debug!(
        "Vibration suppression {}",
        if suppressed { "on" } else { "off" }
    );
    Ok(())
}

/// What [`apply_lock`] has to do to the game process.
#[derive(Debug, PartialEq)]
enum LockEffect {
    Nothing,
    Pause,
    Resume,
}

/// Decides the lock's effect on the game. The lock only undoes a pause it
/// caused itself: if the in-game menu or idle prompt had already frozen the
/// game when the lock fired, unlocking leaves it frozen so the user lands
/// back on that (still paused) menu instead of in a running game the
/// frontend believes is paused.
fn lock_effect(locked: bool, game_paused: bool, paused_by_lock: bool) -> LockEffect {
    match (locked, game_paused) {
        (true, false) => LockEffect::Pause,
        (false, true) if paused_by_lock => LockEffect::Resume,
        _ => LockEffect::Nothing,
    }
}

/// [`apply_lock`] up to the point where windows are raised. A game that Steam
/// or an emulator is still starting counts as paused from here on, and is
/// frozen by [`freeze_started_game`].
fn lock_game(
    locked: bool,
    shared: &SharedLauncherState,
    game_process: &GameProcessManager,
    paused_by_lock: &Mutex<bool>,
) -> Result<LockEffect, LauncherError> {
    let mut paused_by_lock = lock_or_recover(paused_by_lock);
    let asked_at = game_process
        .asked_at()
        .filter(|_| game_process.is_running());
    let Some(asked_at) = asked_at else {
        // No game to pause. The frontend's LockOverlay still covers the
        // screen; nothing else to do.
        *paused_by_lock = false;
        return Ok(LockEffect::Nothing);
    };
    // A game that was started on a locked station, over MQTT, is to be played.
    if locked && !shared.locked_after(asked_at) {
        return Ok(LockEffect::Nothing);
    }
    let paused = game_process.is_paused() || shared.status_snapshot() == LauncherStatus::Overlay;
    let effect = lock_effect(locked, paused, *paused_by_lock);
    if effect == LockEffect::Pause {
        *paused_by_lock = true;
        shared.set_status(LauncherStatus::Overlay);
        game_process.pause()?;
    } else if !locked {
        *paused_by_lock = false;
    }
    Ok(effect)
}

/// The game being started has a process now. A lock given meanwhile, or the
/// in-game menu opened meanwhile, had nothing to freeze yet. Whether that was
/// the case: the launcher then belongs in front of it.
pub fn freeze_started_game(
    shared: &SharedLauncherState,
    game_process: &GameProcessManager,
    paused_by_lock: &Mutex<bool>,
) -> bool {
    let mut paused_by_lock = lock_or_recover(paused_by_lock);
    if !game_process.in_play() {
        return false;
    }
    if shared.status_snapshot() != LauncherStatus::Overlay {
        let asked_at = game_process.asked_at();
        if !asked_at.is_some_and(|asked_at| shared.locked_after(asked_at)) {
            return false;
        }
        *paused_by_lock = true;
        shared.set_status(LauncherStatus::Overlay);
    }
    if let Err(e) = game_process.pause() {
        log::warn!("freezing the game that just started failed: {e}");
    }
    true
}

/// Apply lock-state side effects on the backend.
///
/// On `locked = true`: if a game is running, send SIGSTOP to freeze it,
/// raise the launcher window above whatever is on screen, and flip the
/// launcher status to `Overlay` so the MQTT state reflects "launcher is
/// in front of a paused game". On `locked = false`: SIGCONT the game and
/// hand focus back to its window, unless something other than the lock had
/// paused it (see [`lock_effect`]).
///
/// Idempotent - calling with the same value the launcher already has
/// returns `Ok(())` without doing extra work. The frontend mirrors the
/// flag into the store via `setLocked` either way; this command is only
/// concerned with the OS-level side effects.
#[tauri::command]
pub async fn apply_lock(
    locked: bool,
    app_handle: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<(), LauncherError> {
    let effect = lock_game(
        locked,
        &state.shared,
        &state.game_process,
        &state.paused_by_lock,
    )?;
    if effect == LockEffect::Resume {
        resume_game(&state, "apply_lock")?;
    } else if locked && state.shared.status_snapshot() == LauncherStatus::Overlay {
        crate::window_utils::focus_launcher(&app_handle);
    }
    Ok(())
}

/// Power off the machine. Routed through [`crate::effects::ActionEffects`]
/// so the Settings menu and the MQTT `shutdown` action share one
/// implementation (including the "don't `wait()` on systemctl" subtlety -
/// the binary doesn't return until the host actually powers off).
#[tauri::command]
pub async fn system_shutdown(state: State<'_, AppState>) -> Result<(), LauncherError> {
    state.effects.shutdown_system();
    Ok(())
}

/// Reboot the machine. See [`system_shutdown`] for the effects routing.
#[tauri::command]
pub async fn system_restart(state: State<'_, AppState>) -> Result<(), LauncherError> {
    state.effects.reboot_system();
    Ok(())
}

/// Restart the launcher process itself (in-process Tauri restart), a moment
/// later. This is distinct from `system_restart`, which reboots the whole
/// machine. See [`system_shutdown`] for the effects routing.
#[tauri::command]
pub async fn restart_launcher(state: State<'_, AppState>) -> Result<(), LauncherError> {
    log::info!("restart_launcher requested");
    state.effects.restart_launcher();
    Ok(())
}

// ─── Debug-only test hooks ──────────────────────────────────────────────────
//
// Compiled in ONLY for debug builds (`cargo build`, `tauri dev`) and used for
// manual state inspection from devtools without scraping the DOM. Stripped
// from release artefacts via `#[cfg(debug_assertions)]`, so a shipping
// AppImage exposes nothing.

/// Snapshot of every cross-thread mutable bit of Rust-side state, readable
/// from devtools with a plain `invoke('_test_inspect_state')`.
#[cfg(debug_assertions)]
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DebugStateSnapshot {
    pub launcher_status: LauncherStatus,
    pub current_game_id: Option<String>,
    pub locked: bool,
    pub only_game_id: Option<String>,
    pub locked_category_id: Option<String>,
    pub slideshow_active: bool,
    pub in_game_idle_prompt_active: bool,
    pub controller_count: usize,
    pub vibration_enabled: bool,
    pub vibration_suppressed: bool,
    pub game_running: bool,
    pub game_paused: bool,
    pub current_running_game_id: Option<String>,
    pub playtime_totals: HashMap<String, u64>,
}

/// Debug-only: returns a coherent snapshot of the cross-thread Rust state.
/// Stripped from release builds.
#[cfg(debug_assertions)]
#[tauri::command]
pub async fn _test_inspect_state(
    state: State<'_, AppState>,
) -> Result<DebugStateSnapshot, LauncherError> {
    let launcher_status = state
        .shared
        .launcher_status
        .lock()
        .map_err(|_| LauncherError::LockPoisoned)?
        .clone();
    let current_game_id = state
        .shared
        .current_game_id
        .lock()
        .map_err(|_| LauncherError::LockPoisoned)?
        .clone();
    let locked = *state
        .shared
        .locked
        .lock()
        .map_err(|_| LauncherError::LockPoisoned)?;
    let only_game_id = state
        .shared
        .only_game_id
        .lock()
        .map_err(|_| LauncherError::LockPoisoned)?
        .clone();
    let locked_category_id = state
        .shared
        .locked_category_id
        .lock()
        .map_err(|_| LauncherError::LockPoisoned)?
        .clone();
    let slideshow_active = *state
        .shared
        .slideshow_active
        .lock()
        .map_err(|_| LauncherError::LockPoisoned)?;
    let in_game_idle_prompt_active = *state
        .shared
        .in_game_idle_prompt_active
        .lock()
        .map_err(|_| LauncherError::LockPoisoned)?;
    let controller_count = state.controller_count.load(Ordering::Relaxed);
    let vibration_enabled = state.vibration_enabled.load(Ordering::Relaxed);
    let vibration_suppressed = state.vibration_suppressed.load(Ordering::Relaxed);
    let game_running = state.game_process.is_running();
    let game_paused = state.game_process.is_paused();
    let current_running_game_id = state.game_process.current_game_id_snapshot();
    let playtime_totals = state.playtime.all();

    Ok(DebugStateSnapshot {
        launcher_status,
        current_game_id,
        locked,
        only_game_id,
        locked_category_id,
        slideshow_active,
        in_game_idle_prompt_active,
        controller_count,
        vibration_enabled,
        vibration_suppressed,
        game_running,
        game_paused,
        current_running_game_id,
        playtime_totals,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{sample_game, Launcher};
    use std::sync::Arc;

    // A lock sent while the page was still loading was acknowledged, but the
    // station stayed playable.
    #[test]
    fn a_page_that_starts_late_gets_the_events_it_missed() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let shared = SharedLauncherState::new(tx);
        let nowhere = std::env::temp_dir().join("sidelauncher-no-such-playtime.json");
        let playtime = Arc::new(crate::playtime::PlaytimeStore::load(nowhere));
        let game_process = GameProcessManager::new(playtime);
        let missed = || {
            let events = Mutex::new(Vec::new());
            repeat_events(&shared, &game_process, &|event, payload| {
                events.lock().unwrap().push((event.to_string(), payload));
            });
            events.into_inner().unwrap()
        };
        assert_eq!(missed(), []);

        *shared.locked.lock().unwrap() = true;
        *shared.only_game_id.lock().unwrap() = Some("tetris".into());
        *shared.locked_category_id.lock().unwrap() = Some("arcade".into());
        game_process.pretend_launched("tetris", Instant::now());
        let mut events = missed();
        let (event, started) = events.remove(0);
        assert_eq!(event, "game_started");
        assert_eq!(
            (&started["gameId"], &started["restartable"]),
            (&json!("tetris"), &json!(false))
        );
        assert_eq!(started["launchOption"]["type"], "steam");
        assert_eq!(
            events,
            [
                ("lock_changed".to_string(), json!({ "locked": true })),
                (
                    "only_game_changed".to_string(),
                    json!({ "onlyGameId": "tetris" })
                ),
                (
                    "locked_category_changed".to_string(),
                    json!({ "lockedCategoryId": "arcade" })
                ),
            ]
        );
    }

    #[test]
    fn find_option_picks_the_requested_option() {
        let games = vec![sample_game(
            "g",
            vec![
                Launcher::Steam {
                    app_id: 1,
                    args: vec![],
                },
                Launcher::Steam {
                    app_id: 2,
                    args: vec![],
                },
            ],
        )];
        assert_eq!(
            find_option(&games, "g", None).unwrap().launcher,
            Launcher::Steam {
                app_id: 1,
                args: vec![]
            }
        );
        assert_eq!(
            find_option(&games, "g", Some(1)).unwrap().launcher,
            Launcher::Steam {
                app_id: 2,
                args: vec![]
            }
        );
    }

    #[test]
    fn find_option_rejects_unknown_game_and_out_of_range_option() {
        let games = vec![sample_game(
            "g",
            vec![Launcher::Steam {
                app_id: 1,
                args: vec![],
            }],
        )];
        assert!(matches!(
            find_option(&games, "nope", None),
            Err(LauncherError::GameNotFound(id)) if id == "nope"
        ));
        assert!(matches!(
            find_option(&games, "g", Some(1)),
            Err(LauncherError::LaunchOptionNotFound(_))
        ));
    }

    // A failed launch / stop must never leave the published status pinned on
    // the transitional value - MQTT subscribers would see `launching` or
    // `exiting` forever.
    #[test]
    fn status_after_failed_transition_falls_back_to_menu_with_no_game() {
        assert_eq!(
            status_after_failed_transition(false, false),
            LauncherStatus::Menu
        );
        assert_eq!(
            status_after_failed_transition(false, true),
            LauncherStatus::Menu
        );
    }

    #[test]
    fn status_after_failed_transition_keeps_the_surviving_session() {
        // e.g. `AlreadyRunning` from launch_game, or a kill that failed.
        assert_eq!(
            status_after_failed_transition(true, false),
            LauncherStatus::Playing
        );
        // Paused means the launcher is in front of the game (in-game menu,
        // idle prompt, lock overlay).
        assert_eq!(
            status_after_failed_transition(true, true),
            LauncherStatus::Overlay
        );
    }

    // The screen and MQTT at once: the refused one said `menu` while the other
    // one's game was still coming up.
    #[test]
    fn a_refused_launch_reports_the_one_under_way() {
        let s = Station::new();
        let refused = || {
            roll_back_status(&s.shared, &s.game_process);
            Ok(())
        };
        let launched = s.game_process.launch_exclusive(|| Ok(()), refused, || {});
        assert!(launched.is_ok());
        assert_eq!(s.shared.status_snapshot(), LauncherStatus::Launching);

        roll_back_status(&s.shared, &s.game_process);
        assert_eq!(s.shared.status_snapshot(), LauncherStatus::Menu);
    }

    // The lock must only undo a pause it caused: resuming a game the in-game
    // menu had paused leaves the frontend showing a menu over a running game.
    #[test]
    fn lock_pauses_a_running_game_and_leaves_a_paused_one_alone() {
        assert_eq!(lock_effect(true, false, false), LockEffect::Pause);
        assert_eq!(lock_effect(true, true, false), LockEffect::Nothing);
        // A repeated lock must not re-pause or disown the pause it owns.
        assert_eq!(lock_effect(true, true, true), LockEffect::Nothing);
    }

    #[test]
    fn unlock_resumes_only_a_pause_the_lock_caused() {
        assert_eq!(lock_effect(false, true, true), LockEffect::Resume);
        assert_eq!(lock_effect(false, true, false), LockEffect::Nothing);
        assert_eq!(lock_effect(false, false, true), LockEffect::Nothing);
        assert_eq!(lock_effect(false, false, false), LockEffect::Nothing);
    }

    /// A station, and a game that takes its time to start.
    struct Station {
        shared: Arc<SharedLauncherState>,
        game_process: GameProcessManager,
        paused_by_lock: Mutex<bool>,
    }

    impl Station {
        fn new() -> Self {
            let (tx, _rx) = std::sync::mpsc::channel();
            let nowhere = std::env::temp_dir().join("sidelauncher-no-such-playtime.json");
            let playtime = Arc::new(crate::playtime::PlaytimeStore::load(nowhere));
            Self {
                shared: SharedLauncherState::new(tx),
                game_process: GameProcessManager::new(playtime),
                paused_by_lock: Mutex::new(false),
            }
        }

        fn lock(&self, locked: bool) {
            self.shared.set_locked(locked);
            self.page_hears_of_the_lock(locked);
        }

        fn page_hears_of_the_lock(&self, locked: bool) {
            let effect = lock_game(
                locked,
                &self.shared,
                &self.game_process,
                &self.paused_by_lock,
            );
            // Not `resume_game`: it also looks for the game's window.
            if effect.unwrap() == LockEffect::Resume {
                self.shared.set_status(LauncherStatus::Playing);
            }
        }

        /// The game has its process now. Whether it is frozen.
        fn game_comes_up(&self) -> bool {
            use std::os::unix::process::CommandExt;
            let mut game = std::process::Command::new("sleep")
                .arg("30")
                .process_group(0)
                .spawn()
                .unwrap();
            self.game_process.pretend_process(game.id());
            let raise = freeze_started_game(&self.shared, &self.game_process, &self.paused_by_lock);
            let proc_src = crate::proc::LinuxProcSource;
            let frozen = crate::util::wait_until(
                || crate::proc::read_state(&proc_src, game.id()) == Some('T'),
                std::time::Duration::from_millis(500),
            );
            let _ = game.kill();
            let _ = game.wait();
            assert_eq!((raise, self.game_process.is_paused()), (frozen, frozen));
            frozen
        }
    }

    // The game came up over the lock screen and could be played, while the
    // state topic said `locked: true`.
    #[test]
    fn a_lock_given_while_a_launch_is_prepared_freezes_the_game_once_it_is_up() {
        let s = Station::new();
        let asked_at = launch_moment(&s.shared).unwrap();
        s.lock(true);
        s.game_process.pretend_launched("tetris", asked_at);
        s.shared.set_status(LauncherStatus::Playing);
        assert!(s.game_comes_up());
        assert_eq!(s.shared.status_snapshot(), LauncherStatus::Overlay);
        assert!(*s.paused_by_lock.lock().unwrap(), "unlocking resumes it");
    }

    #[test]
    fn a_lock_given_while_steam_starts_a_game_freezes_it_once_it_is_up() {
        let s = Station::new();
        s.game_process.pretend_launched("tetris", Instant::now());
        s.shared.set_status(LauncherStatus::Playing);
        s.lock(true);
        assert!(s.game_comes_up());
        assert!(*s.paused_by_lock.lock().unwrap(), "unlocking resumes it");
    }

    #[test]
    fn a_lock_lifted_before_the_game_is_up_leaves_it_alone() {
        let s = Station::new();
        s.game_process.pretend_launched("tetris", Instant::now());
        s.shared.set_status(LauncherStatus::Playing);
        s.lock(true);
        s.lock(false);
        assert!(!s.game_comes_up());
        assert_eq!(s.shared.status_snapshot(), LauncherStatus::Playing);
    }

    // Only the launcher's own screen is locked: over MQTT a game can be started
    // for the guest, who then plays it.
    #[test]
    fn a_game_started_on_a_locked_station_is_played() {
        let s = Station::new();
        s.lock(true);
        s.game_process.pretend_launched("tetris", Instant::now());
        s.shared.set_status(LauncherStatus::Playing);
        s.page_hears_of_the_lock(true);
        assert!(!s.game_comes_up());
        assert_eq!(s.shared.status_snapshot(), LauncherStatus::Playing);
    }

    // The page believes that the game waits behind its menu: the next press of
    // Guide closed the menu instead of opening it.
    #[test]
    fn a_game_that_comes_up_behind_the_open_menu_is_frozen() {
        let s = Station::new();
        s.game_process.pretend_launched("tetris", Instant::now());
        s.shared.set_status(LauncherStatus::Overlay);
        assert!(s.game_comes_up());
        assert!(!*s.paused_by_lock.lock().unwrap());
    }

    #[test]
    fn a_locked_screen_starts_no_game() {
        let s = Station::new();
        assert!(launch_moment(&s.shared).is_ok());
        s.lock(true);
        assert!(matches!(
            launch_moment(&s.shared),
            Err(LauncherError::Cancelled)
        ));
    }

    // UNIT-R-14b: normalise_locale must reject anything that could be a path.
    #[test]
    fn normalise_locale_accepts_two_letter_lowercase() {
        assert_eq!(normalise_locale("en"), Some("en".into()));
        assert_eq!(normalise_locale("de"), Some("de".into()));
        assert_eq!(normalise_locale("fr"), Some("fr".into()));
    }

    #[test]
    fn normalise_locale_canonicalises_casing_and_whitespace() {
        assert_eq!(normalise_locale("EN"), Some("en".into()));
        assert_eq!(normalise_locale("De"), Some("de".into()));
        assert_eq!(normalise_locale("  fr  "), Some("fr".into()));
    }

    #[test]
    fn normalise_locale_rejects_path_traversal_attempts() {
        // SEC-13: anything that could form a `help-<...>.md` path
        // outside the appdata sandbox must be refused.
        assert_eq!(normalise_locale(".."), None);
        assert_eq!(normalise_locale("../etc"), None);
        assert_eq!(normalise_locale("/etc/passwd"), None);
        assert_eq!(normalise_locale("e/n"), None);
        assert_eq!(normalise_locale("e.n"), None);
        assert_eq!(normalise_locale("e\\n"), None);
        assert_eq!(normalise_locale("e\0n"), None);
    }

    #[test]
    fn normalise_locale_rejects_wrong_length() {
        assert_eq!(normalise_locale(""), None);
        assert_eq!(normalise_locale("e"), None);
        assert_eq!(normalise_locale("eng"), None);
        assert_eq!(normalise_locale("english"), None);
    }

    #[test]
    fn normalise_locale_rejects_non_alphabetic() {
        assert_eq!(normalise_locale("e1"), None);
        assert_eq!(normalise_locale("e!"), None);
        assert_eq!(normalise_locale("e "), None); // trimmed to "e", which fails the length check
    }
}
