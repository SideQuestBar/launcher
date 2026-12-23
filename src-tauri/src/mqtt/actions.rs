// SPDX-License-Identifier: GPL-3.0-or-later
//! Inbound-message routing and per-action handlers.
//!
//! Each MQTT message lands in [`handle_message`], which resolves the action
//! verb from the topic via [`resolve_action`] (dropping retained replays) and
//! forwards to [`dispatch_action`]. The big match in `dispatch_action` is the
//! canonical list of supported actions; the unit tests below pin the verb
//! table.
//!
//! All side-effecting system actions (`restart`, `reboot`, `shutdown`) go
//! through the [`crate::effects::ActionEffects`] trait so unit tests can
//! verify dispatch without rebooting the machine.

use super::lock_or_recover;
use super::parse_qos;
use super::topics::Topics;
use crate::config::{MqttConfig, RunnersConfig};
use crate::effects::ActionEffects;
use crate::game_process::{GameProcessManager, LaunchRequest};
use crate::mqtt_state::SharedLauncherState;
use crate::types::{
    Category, Game, LauncherError, LauncherStatus, LockChangedPayload,
    LockedCategoryChangedPayload, OnlyGameChangedPayload,
};
use rumqttc::Client;
use serde_json::{json, Value};
use std::sync::Arc;
use tauri::Emitter;

/// Try to extract an id under `key` from various per-command payload shapes:
/// - JSON object `{"<key>":"..."}`
/// - JSON string `"celeste"`
/// - Plain string `celeste` (what HA `select` sends)
fn extract_id(payload: &[u8], parsed: &Option<Value>, key: &str) -> Option<String> {
    if let Some(v) = parsed {
        if let Some(s) = v.get(key).and_then(|x| x.as_str()) {
            return Some(s.to_string());
        }
        if let Some(s) = v.as_str() {
            return Some(s.to_string());
        }
    }
    let raw = std::str::from_utf8(payload).ok()?.trim();
    if raw.is_empty() {
        return None;
    }
    Some(raw.trim_matches('"').to_string())
}

/// Optional `"requestId"` on a JSON-object command payload, echoed back on
/// `cmd_result` so the sender can tell its ack from another one for the same
/// action. Bounded so a stray payload can't bloat the ack.
fn extract_request_id(parsed: &Option<Value>) -> Option<String> {
    parsed
        .as_ref()
        .and_then(|v| v.get("requestId"))
        .and_then(|x| x.as_str())
        .filter(|s| !s.is_empty() && s.len() <= 128)
        .map(str::to_string)
}

fn command_result_payload(
    action: &str,
    ok: bool,
    message: &str,
    request_id: Option<&str>,
) -> Value {
    let mut payload = json!({
        "action": action,
        "ok": ok,
        "message": message,
    });
    if let Some(id) = request_id {
        payload["requestId"] = Value::from(id);
    }
    payload
}

fn extract_game_id(payload: &[u8], parsed: &Option<Value>) -> Option<String> {
    extract_id(payload, parsed, "gameId")
}

/// The launch option a `launch_game` JSON payload asks for.
#[derive(Debug, PartialEq, Eq)]
enum OptionPick {
    /// `"launchOption": n`, 1-based to match the `launch/<n>.jpg` numbering
    /// of the game package; held as a 0-based index.
    Index(usize),
    /// `"launchOption": "alcatraz"`: the option's `id` in the manifest.
    Id(String),
}

impl OptionPick {
    /// The 0-based index of the option in `game`, if it has it.
    fn index_in(&self, game: &crate::types::Game) -> Option<usize> {
        match self {
            OptionPick::Index(i) => (*i < game.launch_options.len()).then_some(*i),
            OptionPick::Id(id) => game
                .launch_options
                .iter()
                .position(|o| o.id.as_deref() == Some(id.as_str())),
        }
    }
}

impl std::fmt::Display for OptionPick {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OptionPick::Index(i) => write!(f, "{}", i + 1),
            OptionPick::Id(id) => write!(f, "'{id}'"),
        }
    }
}

/// Optional `"launchOption"` on a `launch_game` JSON payload: a 1-based
/// number or an option id. Absent → `Ok(None)` (the first option).
fn extract_launch_option(parsed: &Option<Value>) -> Result<Option<OptionPick>, String> {
    let Some(raw) = parsed.as_ref().and_then(|v| v.get("launchOption")) else {
        return Ok(None);
    };
    if let Some(id) = raw.as_str() {
        return if crate::games::is_launch_option_id(id) {
            Ok(Some(OptionPick::Id(id.to_string())))
        } else {
            Err(format!(
                "launchOption must be a launch option id or number, got {raw}"
            ))
        };
    }
    raw.as_u64()
        .and_then(|n| n.checked_sub(1))
        .and_then(|i| usize::try_from(i).ok())
        .map(|i| Some(OptionPick::Index(i)))
        .ok_or_else(|| format!("launchOption must be a positive integer (1 = first), got {raw}"))
}

/// Sentinel strings on the `only_game` topic that explicitly clear the
/// restriction, in addition to an empty payload.
fn is_only_game_clear_sentinel(s: &str) -> bool {
    matches!(
        s.to_lowercase().as_str(),
        "" | "all" | "all_games" | "any" | "clear" | "reset" | "none" | "null"
    )
}

/// Optional `"sessionId"` of a `sign_out` / `refresh_player` JSON payload: the
/// one player session it is about (see `Players::sign_out_remote`).
fn extract_session_id(parsed: &Option<Value>) -> Option<String> {
    parsed
        .as_ref()
        .and_then(|v| v.get("sessionId"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

/// The ack of `cmd/sign_out`: `None` with player sign-in off, otherwise
/// whether somebody was signed in.
fn sign_out_result(signed_out: Option<bool>) -> (bool, &'static str) {
    match signed_out {
        None => (false, "player sign-in is off"),
        Some(true) => (true, "player signed out"),
        // Nobody to sign out is what the sender wanted anyway.
        Some(false) => (true, "nobody was signed in"),
    }
}

/// The ack of `cmd/refresh_player`, like [`sign_out_result`].
fn refresh_player_result(refreshed: Option<bool>) -> (bool, &'static str) {
    match refreshed {
        None => (false, "player sign-in is off"),
        Some(true) => (true, "refreshing the player"),
        Some(false) => (true, "nobody to refresh"),
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn dispatch_action(
    action: &str,
    parsed: &Option<Value>,
    raw_payload: &[u8],
    shared: &Arc<SharedLauncherState>,
    app_handle: &tauri::AppHandle,
    games: &[Game],
    categories: &[Category],
    game_process: &Arc<GameProcessManager>,
    runners: &Arc<RunnersConfig>,
    cfg: &MqttConfig,
    client: &Client,
    topics: &Topics,
    effects: &dyn ActionEffects,
) {
    log::info!("MQTT action: {}", action);

    // Captures `action` rather than taking it as an argument: acking under a
    // hard-coded verb (`"lock"` for a `lock_toggle` command) silently breaks
    // automations that match on `cmd_result.action`.
    let request_id = extract_request_id(parsed);
    let publish_result = {
        let (client, topic, qos) = (client.clone(), topics.cmd_result.clone(), cfg.qos);
        let (action, request_id) = (action.to_string(), request_id.clone());
        move |ok: bool, message: &str| {
            let payload = command_result_payload(&action, ok, message, request_id.as_deref());
            if let Ok(s) = serde_json::to_string(&payload) {
                // try_publish (non-blocking) - `dispatch_action` runs on the network
                // thread that drives the eventloop. A blocking `publish` here could
                // deadlock if the request queue is saturated. Dropping an ack on a
                // full queue is acceptable.
                if let Err(e) = client.try_publish(&topic, parse_qos(qos), false, s) {
                    log::debug!("MQTT cmd_result drop ({action}): {e}");
                }
            }
        }
    };

    match action {
        "restart" | "quit" | "reboot" | "shutdown" => {
            run_system_action(action, cfg.allow_system_actions, effects, &publish_result);
        }
        "open_url" => {
            use tauri::Manager;
            let url = crate::browser::extract_url(raw_payload, parsed)
                .ok_or_else(|| "open_url needs a url".to_string())
                .and_then(|raw| crate::browser::validate_url(&raw));
            let opened = url.and_then(|url| {
                page_allowed(game_process)?;
                let dir = app_handle
                    .try_state::<crate::AppState>()
                    .map(|s| s.app_data_dir.clone())
                    .ok_or("the launcher is still starting")?;
                crate::browser::open(app_handle, shared, &dir, &url)
            });
            match opened {
                Ok(()) => publish_result(true, "page opened"),
                Err(e) => publish_result(false, &e),
            }
        }
        "close_url" => {
            if crate::browser::close(app_handle, shared) {
                publish_result(true, "page closed");
            } else {
                publish_result(true, "no page was open");
            }
        }
        "sync" => {
            use tauri::Manager;
            let remote = app_handle
                .try_state::<crate::AppState>()
                .and_then(|s| s.remote.clone());
            let request = remote.as_ref().map(|r| move || r.request_sync());
            crate::remote::run_sync_action(
                request.as_ref().map(|f| f as &dyn Fn() -> bool),
                &publish_result,
            );
        }
        "check_updates" | "system_update" => {
            use tauri::Manager;
            let updates = app_handle
                .try_state::<crate::AppState>()
                .map(|s| Arc::clone(&s.system_updates));
            run_update_action(
                action,
                cfg.allow_system_actions,
                &|install| match &updates {
                    None => (false, "the launcher is still starting"),
                    Some(u) if install => u.request_install(),
                    Some(u) => u.request_check(),
                },
                &publish_result,
            );
        }
        "check_launcher_update" | "launcher_update" => {
            use tauri::Manager;
            let updates = app_handle
                .try_state::<crate::AppState>()
                .map(|s| Arc::clone(&s.launcher_updates));
            let (ok, message) = match updates {
                None => (false, "the launcher is still starting"),
                Some(u) if action == "launcher_update" => u.request_install(app_handle),
                Some(u) => u.request_check(app_handle),
            };
            publish_result(ok, message);
        }
        "upload_logs" => {
            use tauri::Manager;
            let remote = app_handle
                .try_state::<crate::AppState>()
                .and_then(|s| s.remote.clone());
            let (ok, message) = crate::remote::upload_logs_result(
                remote.map(|r| r.upload_logs(request_id.clone())),
            );
            publish_result(ok, &message);
        }
        "lock" | "lock_toggle" => {
            let new_locked = !*lock_or_recover(&shared.locked);
            set_lock(app_handle, shared, new_locked);
            publish_result(true, if new_locked { "locked" } else { "unlocked" });
        }
        "lock_set" => {
            let want = parsed
                .as_ref()
                .and_then(|v| v.get("locked").and_then(|x| x.as_bool()))
                .or_else(|| {
                    let s = std::str::from_utf8(raw_payload).ok()?.trim().to_lowercase();
                    match s.as_str() {
                        "on" | "true" | "1" => Some(true),
                        "off" | "false" | "0" => Some(false),
                        _ => None,
                    }
                });
            match want {
                Some(target) => {
                    set_lock(app_handle, shared, target);
                    publish_result(true, if target { "locked" } else { "unlocked" });
                }
                None => publish_result(false, "missing/invalid payload"),
            }
        }
        "close_game" => match close_game(shared, game_process) {
            Ok(true) => publish_result(true, "stop requested"),
            Ok(false) => publish_result(false, "no game running"),
            Err(e) => {
                log::warn!("MQTT close_game failed: {}", e);
                publish_result(false, &e.to_string());
            }
        },
        "launch_game" => {
            let game_id = match extract_game_id(raw_payload, parsed) {
                Some(id) if !id.is_empty() => id,
                _ => {
                    log::warn!("MQTT launch_game: missing gameId");
                    publish_result(false, "missing gameId");
                    reset_launch_request(shared);
                    return;
                }
            };

            let pick = match extract_launch_option(parsed) {
                Ok(o) => o,
                Err(e) => {
                    log::warn!("MQTT launch_game: {e}");
                    publish_result(false, &e);
                    reset_launch_request(shared);
                    return;
                }
            };

            // Set last_launch_request so the state JSON reflects the
            // pending dispatch, then clear it after the launch attempt
            // completes - that's the round-trip HA needs to see in order
            // to drop its dropdown selection back to "".
            {
                let mut last = lock_or_recover(&shared.last_launch_request);
                *last = Some(game_id.clone());
            }
            shared.trigger_publish();

            match games.iter().find(|g| g.id == game_id) {
                Some(game) => {
                    let option = match &pick {
                        Some(pick) => pick.index_in(game),
                        None => Some(0),
                    };
                    let Some(launch_option) = option.and_then(|i| game.launch_options.get(i))
                    else {
                        let asked = pick.as_ref().map_or("1".to_string(), ToString::to_string);
                        log::warn!("MQTT launch_game: '{game_id}' has no launch option {asked}");
                        publish_result(
                            false,
                            &format!(
                                "'{game_id}' has {} launch option(s)",
                                game.launch_options.len()
                            ),
                        );
                        reset_launch_request(shared);
                        return;
                    };
                    if launch_option.personal_save {
                        log::warn!("MQTT launch_game: '{game_id}' option is a personal save");
                        publish_result(
                            false,
                            "personal saves can only be started on the station by a signed-in player",
                        );
                        reset_launch_request(shared);
                        return;
                    }
                    let request = LaunchRequest {
                        game_id: game_id.clone(),
                        option,
                        launch_option: launch_option.clone(),
                        slot: None,
                        asked_at: std::time::Instant::now(),
                    };
                    let (app, game_process) = (app_handle.clone(), Arc::clone(game_process));
                    let (shared, runners) = (Arc::clone(shared), Arc::clone(runners));
                    let publish_result = publish_result.clone();
                    // This thread keeps the connection to the broker alive and
                    // takes the next command, `close_game` for one. The launch
                    // can take a minute, while a player's save is loaded.
                    std::thread::spawn(move || {
                        let launched = launch_with_status_rollback(&shared, &game_process, || {
                            // It is kept in front of everything, the game included.
                            crate::browser::close(&app, &shared);
                            crate::launch::start(&app, &game_process, &shared, &runners, &request)
                        });
                        match launched {
                            Ok(()) => publish_result(true, &format!("launching {game_id}")),
                            Err(e) => {
                                log::warn!("MQTT launch_game failed: {e}");
                                publish_result(false, &e.to_string());
                            }
                        }
                        reset_launch_request(&shared);
                    });
                    return;
                }
                None => {
                    log::warn!("MQTT launch_game: game '{}' not found", game_id);
                    publish_result(false, &format!("unknown gameId '{}'", game_id));
                }
            }

            // Always reset - even on failure, HA shouldn't think the
            // selection is still pending.
            reset_launch_request(shared);
        }
        "only_game" => {
            // Payload semantics:
            //   - missing / empty payload → clear the restriction
            //   - one of the sentinels in `is_only_game_clear_sentinel`
            //     ("all", "reset", "clear", …) → clear the restriction
            //     even if a user accidentally typed something into the
            //     HA select instead of picking the empty entry
            //   - same gameId as currently set → toggle off (clear)
            //   - unknown gameId → reject so we don't silently lock the
            //     launcher onto a non-existent game
            //   - new gameId → set
            let raw_id = extract_game_id(raw_payload, parsed);
            let requested_id = raw_id.filter(|s| !s.is_empty() && !is_only_game_clear_sentinel(s));

            if let Some(req) = requested_id
                .as_ref()
                .filter(|req| !games.iter().any(|g| &g.id == *req))
            {
                log::warn!("MQTT only_game: unknown gameId '{}'", req);
                publish_result(false, &format!("unknown gameId '{}'", req));
                return;
            }

            let new_only = {
                let mut og = lock_or_recover(&shared.only_game_id);
                let new_val = match (&*og, &requested_id) {
                    (Some(current), Some(requested)) if current == requested => None,
                    _ => requested_id.clone(),
                };
                *og = new_val.clone();
                new_val
            };
            shared.trigger_publish();
            let _ = app_handle.emit(
                "only_game_changed",
                OnlyGameChangedPayload {
                    only_game_id: new_only.clone(),
                },
            );
            publish_result(
                true,
                &format!("only_game={}", new_only.as_deref().unwrap_or("(cleared)")),
            );
        }
        "clear_only_game" | "reset_only_game" => {
            // Explicit reset - equivalent to publishing "" to the
            // `only_game` topic, but clearer in dashboards and logs.
            let was_set = {
                let mut og = lock_or_recover(&shared.only_game_id);
                let was = og.is_some();
                *og = None;
                was
            };
            shared.trigger_publish();
            let _ = app_handle.emit(
                "only_game_changed",
                OnlyGameChangedPayload { only_game_id: None },
            );
            publish_result(
                true,
                if was_set {
                    "only_game cleared"
                } else {
                    "only_game already cleared"
                },
            );
        }
        "lock_category" => {
            // Payload may be a JSON `{"categoryId":"..."}`, a JSON
            // string, or the raw category id. An empty / sentinel
            // payload clears the lock - same semantics as `only_game`.
            let raw_id = extract_category_id(raw_payload, parsed);
            let requested_id = raw_id.filter(|s| !s.is_empty() && !is_only_game_clear_sentinel(s));

            if let Some(req) = requested_id
                .as_ref()
                .filter(|req| !categories.iter().any(|c| &c.id == *req))
            {
                log::warn!("MQTT lock_category: unknown categoryId '{}'", req);
                publish_result(false, &format!("unknown categoryId '{}'", req));
                return;
            }

            let new_locked = {
                let mut lc = lock_or_recover(&shared.locked_category_id);
                let new_val = match (&*lc, &requested_id) {
                    (Some(current), Some(requested)) if current == requested => None,
                    _ => requested_id.clone(),
                };
                *lc = new_val.clone();
                new_val
            };
            shared.trigger_publish();
            let _ = app_handle.emit(
                "locked_category_changed",
                LockedCategoryChangedPayload {
                    locked_category_id: new_locked.clone(),
                },
            );
            publish_result(
                true,
                &format!(
                    "locked_category={}",
                    new_locked.as_deref().unwrap_or("(cleared)")
                ),
            );
        }
        "notify" => match crate::toast::Toast::from_command(raw_payload, parsed) {
            Ok(toast) => {
                crate::toast::queue(toast);
                publish_result(true, "notification shown");
            }
            Err(e) => publish_result(false, &e),
        },
        "sign_out" | "player_sign_out" => {
            let (ok, message) = sign_out_result(
                crate::remote::players(app_handle)
                    .map(|players| players.sign_out_remote(extract_session_id(parsed).as_deref())),
            );
            publish_result(ok, message);
        }
        "refresh_player" => {
            let (ok, message) = refresh_player_result(
                crate::remote::players(app_handle)
                    .map(|players| players.refresh_remote(extract_session_id(parsed).as_deref())),
            );
            publish_result(ok, message);
        }
        "easter_egg" => {
            // `ok` means "event dispatched to the frontend", not "overlay
            // opened" - the frontend gates it (playing / locked / …).
            let _ = app_handle.emit("easter_egg_triggered", ());
            publish_result(true, "easter egg event dispatched");
        }
        "slideshow" | "start_slideshow" => {
            // Same caveat as `easter_egg`: the frontend decides whether the
            // slideshow may actually start.
            let _ = app_handle.emit("slideshow_triggered", ());
            publish_result(true, "slideshow event dispatched");
        }
        "unlock_category" | "clear_locked_category" => {
            let was_set = {
                let mut lc = lock_or_recover(&shared.locked_category_id);
                let was = lc.is_some();
                *lc = None;
                was
            };
            shared.trigger_publish();
            let _ = app_handle.emit(
                "locked_category_changed",
                LockedCategoryChangedPayload {
                    locked_category_id: None,
                },
            );
            publish_result(
                true,
                if was_set {
                    "locked_category cleared"
                } else {
                    "locked_category already cleared"
                },
            );
        }
        _ => {
            log::warn!("MQTT: unknown action '{}'", action);
            publish_result(false, "unknown action");
        }
    }
}

fn page_allowed(game_process: &GameProcessManager) -> Result<(), String> {
    if game_process.is_running_or_launching() {
        return Err("a game is running - close it first".to_string());
    }
    Ok(())
}

/// Locks or unlocks the launcher for somebody who asked for it.
fn set_lock(app_handle: &tauri::AppHandle, shared: &SharedLauncherState, locked: bool) {
    crate::browser::keep_lock();
    shared.set_locked(locked);
    shared.trigger_publish();
    let _ = app_handle.emit("lock_changed", LockChangedPayload { locked });
}

/// Clears `last_launch_request` and republishes the state, so that HA's
/// launch-game select widget snaps back to blank. Called on every way out of
/// `launch_game` (success, missing payload, unknown game, spawn error), so that
/// the widget can never get stuck holding a stale value.
fn reset_launch_request(shared: &SharedLauncherState) {
    *lock_or_recover(&shared.last_launch_request) = None;
    shared.trigger_publish();
}

/// Move the launcher into `Launching`, run `launch`, and roll the status back
/// when the attempt fails.
///
/// Only a successful launch spawns the watcher thread that later moves the
/// status on to `Playing` / `Menu`; without the rollback an `AlreadyRunning`
/// or spawn failure would leave `launching` published as the launcher's state
/// indefinitely.
fn launch_with_status_rollback(
    shared: &SharedLauncherState,
    game_process: &GameProcessManager,
    launch: impl FnOnce() -> Result<(), LauncherError>,
) -> Result<(), LauncherError> {
    shared.set_status(LauncherStatus::Launching);
    launch().inspect_err(|_| crate::commands::roll_back_status(shared, game_process))
}

/// Move the launcher into `Exiting` and run `stop`, but only when a game is
/// actually running. `GameProcessManager::stop` returns `Ok` when there is
/// nothing to kill and no watcher thread exists to move the status back out
/// of `Exiting`, so an unconditional transition latches the published state
/// there forever. Returns whether a stop was actually requested.
///
/// Shared with the Tauri commands that close a game, which have the same
/// problem whenever the game exits on its own just before the request lands.
pub(crate) fn close_game_with_status(
    shared: &SharedLauncherState,
    running: bool,
    stop: impl FnOnce() -> Result<(), LauncherError>,
) -> Result<bool, LauncherError> {
    if !running {
        return Ok(false);
    }
    let previous = shared.status_snapshot();
    shared.set_status(LauncherStatus::Exiting);
    match stop() {
        Ok(()) => Ok(true),
        Err(e) => {
            shared.set_status(previous);
            Err(e)
        }
    }
}

/// Closes the running game for good, or the one being started; whether there
/// was one.
pub(crate) fn close_game(
    shared: &SharedLauncherState,
    game_process: &GameProcessManager,
) -> Result<bool, LauncherError> {
    close_game_with_status(shared, game_process.is_running_or_launching(), || {
        game_process.stop()
    })
}

fn extract_category_id(payload: &[u8], parsed: &Option<Value>) -> Option<String> {
    extract_id(payload, parsed, "categoryId")
}

/// Gate and run one of the destructive system verbs. Factored out of
/// `dispatch_action` (which needs an `AppHandle` and a live MQTT client) so
/// the verb table is unit-testable with a `RecordingEffects` fake.
///
/// Ordering matters for `restart`: the ack is queued *before* calling
/// [`ActionEffects::restart_launcher`], and the production impl restarts a
/// moment later so the connection thread - the caller - can still send it.
fn run_system_action(
    action: &str,
    allowed: bool,
    effects: &dyn ActionEffects,
    publish_result: &dyn Fn(bool, &str),
) {
    if !allowed {
        log::warn!("MQTT: {action} blocked (allow_system_actions=false)");
        publish_result(false, "blocked: allow_system_actions=false");
        return;
    }
    match action {
        "restart" => {
            publish_result(true, "restarting launcher");
            effects.restart_launcher();
        }
        "quit" => {
            publish_result(true, "closing the launcher");
            effects.quit_launcher();
        }
        "reboot" => {
            effects.reboot_system();
            publish_result(true, "system reboot requested");
        }
        "shutdown" => {
            effects.shutdown_system();
            publish_result(true, "system shutdown requested");
        }
        other => {
            log::error!("run_system_action called with non-system verb '{other}'");
            publish_result(false, "unknown action");
        }
    }
}

/// `check_updates` only looks; `system_update` ends in a reboot, so it is gated
/// like one. `request` gets whether to install and returns the ack.
fn run_update_action(
    action: &str,
    allowed: bool,
    request: &dyn Fn(bool) -> (bool, &'static str),
    publish_result: &dyn Fn(bool, &str),
) {
    let install = action == "system_update";
    if install && !allowed {
        log::warn!("MQTT: {action} blocked (allow_system_actions=false)");
        publish_result(false, "blocked: allow_system_actions=false");
        return;
    }
    let (ok, message) = request(install);
    publish_result(ok, message);
}

/// Resolve the action verb for an inbound message, or `None` when the message
/// must not be acted on.
///
/// Retained publishes are dropped: the launcher connects with a clean session,
/// so the broker re-delivers every retained message on `cmd/+` / `locked/set`
/// after each CONNACK. A retained `cmd/shutdown` would otherwise power the
/// machine off, boot, reconnect and power off again - an unrecoverable loop.
pub(super) fn resolve_action(topic: &str, retain: bool, topics: &Topics) -> Option<String> {
    if retain {
        log::warn!(
            "MQTT: ignoring retained message on '{}' - retained inbound commands are broker \
             replays, not fresh requests. Clear it by publishing an empty retained payload.",
            topic
        );
        return None;
    }
    if topic == topics.locked_set {
        return Some("lock_set".to_string());
    }
    if let Some(suffix) = topic.strip_prefix(&topics.cmd_prefix) {
        return Some(suffix.to_string());
    }
    log::warn!("MQTT: unhandled message on topic '{}'", topic);
    None
}

/// Handle an inbound message. Resolves the action verb from the topic
/// (either the HA-style `locked/set` switch or one of the per-command
/// `cmd/<verb>` topics) and forwards to `dispatch_action`.
#[allow(clippy::too_many_arguments)]
pub(super) fn handle_message(
    topic: &str,
    payload: &[u8],
    retain: bool,
    shared: &Arc<SharedLauncherState>,
    app_handle: &tauri::AppHandle,
    games: &[Game],
    categories: &[Category],
    game_process: &Arc<GameProcessManager>,
    runners: &Arc<RunnersConfig>,
    cfg: &MqttConfig,
    client: &Client,
    topics: &Topics,
    effects: &dyn ActionEffects,
) {
    let Some(action) = resolve_action(topic, retain, topics) else {
        return;
    };
    let parsed: Option<Value> = serde_json::from_slice(payload).ok();

    dispatch_action(
        &action,
        &parsed,
        payload,
        shared,
        app_handle,
        games,
        categories,
        game_process,
        runners,
        cfg,
        client,
        topics,
        effects,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(raw: &[u8]) -> Option<Value> {
        serde_json::from_slice(raw).ok()
    }

    fn fresh_shared() -> Arc<SharedLauncherState> {
        let (tx, _rx) = std::sync::mpsc::channel();
        SharedLauncherState::new(tx)
    }

    fn no_game() -> GameProcessManager {
        let nowhere = std::env::temp_dir().join("sidelauncher-no-such-playtime.json");
        GameProcessManager::new(Arc::new(crate::playtime::PlaytimeStore::load(nowhere)))
    }

    // ── resolve_action / retained inbound (MQTT-35) ─────────────────────────

    #[test]
    fn sign_out_may_name_the_session_to_end() {
        let parsed = |s: &str| serde_json::from_str::<Value>(s).ok();
        assert_eq!(
            extract_session_id(&parsed(r#"{"sessionId":"0b5d","requestId":"r"}"#)).as_deref(),
            Some("0b5d")
        );
        assert_eq!(extract_session_id(&parsed(r#"{"requestId":"r"}"#)), None);
        assert_eq!(extract_session_id(&parsed(r#"{"sessionId":" "}"#)), None);
        assert_eq!(extract_session_id(&parsed(r#"{"sessionId":7}"#)), None);
        assert_eq!(extract_session_id(&None), None);
    }

    #[test]
    fn sign_out_acks_say_what_happened() {
        assert_eq!(sign_out_result(None), (false, "player sign-in is off"));
        assert_eq!(sign_out_result(Some(true)), (true, "player signed out"));
        assert_eq!(sign_out_result(Some(false)), (true, "nobody was signed in"));
    }

    #[test]
    fn refresh_player_acks_say_what_happened() {
        assert_eq!(
            refresh_player_result(None),
            (false, "player sign-in is off")
        );
        assert_eq!(
            refresh_player_result(Some(true)),
            (true, "refreshing the player")
        );
        assert_eq!(
            refresh_player_result(Some(false)),
            (true, "nobody to refresh")
        );
    }

    #[test]
    fn retained_inbound_messages_are_never_dispatched() {
        // A retained cmd/shutdown is re-delivered by the broker on every
        // CONNACK (clean session), so acting on it would power the machine
        // off, boot, reconnect, power off again.
        let topics = Topics::new("gamestation", "cab-01");
        for topic in [
            "gamestation/cab-01/cmd/shutdown",
            "gamestation/cab-01/cmd/launch_game",
            "gamestation/cab-01/locked/set",
        ] {
            assert_eq!(
                resolve_action(topic, true, &topics),
                None,
                "retained publish on {topic} must not resolve to an action"
            );
        }
    }

    #[test]
    fn live_inbound_messages_resolve_to_their_verb() {
        let topics = Topics::new("gamestation", "cab-01");
        assert_eq!(
            resolve_action("gamestation/cab-01/cmd/shutdown", false, &topics).as_deref(),
            Some("shutdown")
        );
        assert_eq!(
            resolve_action("gamestation/cab-01/locked/set", false, &topics).as_deref(),
            Some("lock_set")
        );
        assert_eq!(
            resolve_action("gamestation/other-cab/cmd/shutdown", false, &topics),
            None
        );
    }

    // ── launch_game status rollback (MQTT-36) ───────────────────────────────

    #[test]
    fn failed_launch_rolls_the_status_back() {
        let shared = fresh_shared();
        shared.set_status(LauncherStatus::Menu);
        let res = launch_with_status_rollback(&shared, &no_game(), || {
            // `cmd/close_game` calls it off meanwhile.
            shared.set_status(LauncherStatus::Exiting);
            Err(LauncherError::Cancelled)
        });
        assert!(res.is_err());
        assert_eq!(
            shared.status_snapshot(),
            LauncherStatus::Menu,
            "a failed launch must not leave `launching` published"
        );
    }

    // Two commands at once, and the first one's game came up in between.
    #[test]
    fn a_refused_launch_leaves_the_running_game_its_status() {
        let (shared, game_process) = (fresh_shared(), no_game());
        shared.set_status(LauncherStatus::Launching);
        let refused = launch_with_status_rollback(&shared, &game_process, || {
            game_process.pretend_launched("celeste", std::time::Instant::now());
            shared.set_status_and_game(LauncherStatus::Playing, Some("celeste".into()));
            Err(LauncherError::AlreadyRunning)
        });
        assert!(refused.is_err());
        assert_eq!(shared.status_snapshot(), LauncherStatus::Playing);
    }

    #[test]
    fn successful_launch_stays_in_launching() {
        // The watcher thread spawned by a successful launch is what moves the
        // status on from here - the helper must not undo it.
        let shared = fresh_shared();
        shared.set_status(LauncherStatus::Menu);
        assert!(launch_with_status_rollback(&shared, &no_game(), || Ok(())).is_ok());
        assert_eq!(shared.status_snapshot(), LauncherStatus::Launching);
    }

    // Firefox came up and stayed in front of the game.
    #[test]
    fn no_page_is_opened_over_a_game_that_is_being_started() {
        let game_process = no_game();
        assert_eq!(page_allowed(&game_process), Ok(()));

        let refused = || {
            assert!(page_allowed(&game_process).is_err());
            Ok(())
        };
        let launched = game_process.launch_exclusive(refused, refused, || {});
        assert!(launched.is_ok());

        game_process.pretend_launched("celeste", std::time::Instant::now());
        assert!(page_allowed(&game_process).is_err());
    }

    // ── close_game gating (MQTT-37) ─────────────────────────────────────────

    #[test]
    fn close_game_with_nothing_running_does_not_latch_exiting() {
        let shared = fresh_shared();
        shared.set_status(LauncherStatus::Menu);
        let mut stop_called = false;
        let res = close_game_with_status(&shared, false, || {
            stop_called = true;
            Ok(())
        });
        assert_eq!(res.ok(), Some(false), "ack must report that nothing ran");
        assert!(!stop_called);
        assert_eq!(shared.status_snapshot(), LauncherStatus::Menu);
    }

    #[test]
    fn close_game_transitions_to_exiting_while_a_game_runs() {
        let shared = fresh_shared();
        shared.set_status(LauncherStatus::Playing);
        assert_eq!(
            close_game_with_status(&shared, true, || Ok(())).ok(),
            Some(true)
        );
        assert_eq!(shared.status_snapshot(), LauncherStatus::Exiting);
    }

    #[test]
    fn close_game_rolls_back_when_stop_fails() {
        let shared = fresh_shared();
        shared.set_status(LauncherStatus::Playing);
        let res = close_game_with_status(&shared, true, || Err(LauncherError::LockPoisoned));
        assert!(res.is_err());
        assert_eq!(shared.status_snapshot(), LauncherStatus::Playing);
    }

    #[test]
    fn close_game_calls_off_a_launch_under_way() {
        let shared = fresh_shared();
        let dir = tempfile::TempDir::new().unwrap();
        let playtime = crate::playtime::PlaytimeStore::load(dir.path().join("playtime.json"));
        let game_process = GameProcessManager::new(Arc::new(playtime));
        assert!(matches!(close_game(&shared, &game_process), Ok(false)));

        let mut closed = None;
        let launched = game_process.launch_exclusive(
            || {
                closed = Some(close_game(&shared, &game_process));
                Ok(())
            },
            || Ok(()),
            || {},
        );
        assert!(matches!(closed, Some(Ok(true))), "{closed:?}");
        assert!(matches!(launched, Err(LauncherError::Cancelled)));
    }

    // ── run_system_action (UNIT-R-18) ───────────────────────────────────────

    #[test]
    fn system_actions_route_to_matching_effects() {
        let fx = crate::effects::RecordingEffects::new();
        let acks = std::sync::Mutex::new(Vec::<bool>::new());
        let publish = |ok: bool, _m: &str| acks.lock().unwrap().push(ok);

        run_system_action("reboot", true, &fx, &publish);
        run_system_action("shutdown", true, &fx, &publish);
        run_system_action("restart", true, &fx, &publish);

        assert_eq!(
            fx.snapshot(),
            vec!["reboot_system", "shutdown_system", "restart_launcher"]
        );
        let acks = acks.lock().unwrap();
        assert_eq!(acks.len(), 3);
        assert!(acks.iter().all(|ok| *ok));
    }

    #[test]
    fn restart_acks_before_invoking_the_never_returning_effect() {
        // Interleaved recorder: pushes into one log from both the ack
        // closure and the effect, pinning the publish-before-restart order.
        struct OrderedEffects<'a>(&'a std::sync::Mutex<Vec<&'static str>>);
        impl ActionEffects for OrderedEffects<'_> {
            fn restart_launcher(&self) {
                self.0.lock().unwrap().push("effect");
            }
            fn quit_launcher(&self) {}
            fn reboot_system(&self) {}
            fn shutdown_system(&self) {}
        }
        let log = std::sync::Mutex::new(Vec::new());
        let fx = OrderedEffects(&log);
        let publish = |_: bool, _: &str| log.lock().unwrap().push("ack");
        run_system_action("restart", true, &fx, &publish);
        assert_eq!(*log.lock().unwrap(), vec!["ack", "effect"]);
    }

    #[test]
    fn a_system_update_is_gated_like_a_reboot_but_a_check_is_not() {
        let run = |action: &str, allowed: bool| {
            let asked = std::cell::RefCell::new(Vec::new());
            let acks = std::cell::RefCell::new(Vec::new());
            run_update_action(
                action,
                allowed,
                &|install| {
                    asked.borrow_mut().push(install);
                    (true, "ok")
                },
                &|ok, m| acks.borrow_mut().push((ok, m.to_string())),
            );
            (asked.into_inner(), acks.into_inner())
        };
        assert_eq!(run("system_update", true).0, [true]);
        let (asked, acks) = run("system_update", false);
        assert!(asked.is_empty());
        assert_eq!(
            acks,
            [(false, "blocked: allow_system_actions=false".to_string())]
        );
        assert_eq!(
            run("check_updates", false),
            (vec![false], vec![(true, "ok".to_string())])
        );
    }

    #[test]
    fn system_actions_blocked_when_not_allowed() {
        let fx = crate::effects::RecordingEffects::new();
        let publish = |ok: bool, m: &str| {
            assert!(!ok);
            assert!(m.contains("allow_system_actions"));
        };
        run_system_action("restart", false, &fx, &publish);
        run_system_action("reboot", false, &fx, &publish);
        run_system_action("shutdown", false, &fx, &publish);
        assert!(fx.snapshot().is_empty());
    }

    // ── extract_launch_option ───────────────────────────────────────────────

    #[test]
    fn extract_launch_option_is_one_based_and_optional() {
        let raw = br#"{"gameId":"celeste","launchOption":2}"#;
        assert_eq!(
            extract_launch_option(&parse(raw)),
            Ok(Some(OptionPick::Index(1)))
        );
        let raw = br#"{"gameId":"thps4","launchOption":"alcatraz"}"#;
        assert_eq!(
            extract_launch_option(&parse(raw)),
            Ok(Some(OptionPick::Id("alcatraz".into())))
        );
        let raw = br#"{"gameId":"celeste"}"#;
        assert_eq!(extract_launch_option(&parse(raw)), Ok(None));
        let raw = b"celeste";
        assert_eq!(extract_launch_option(&parse(raw)), Ok(None));
    }

    #[test]
    fn extract_launch_option_rejects_zero_and_non_integers() {
        for raw in [
            &br#"{"launchOption":0}"#[..],
            br#"{"launchOption":-1}"#,
            br#"{"launchOption":"Not an id"}"#,
            br#"{"launchOption":1.5}"#,
        ] {
            assert!(extract_launch_option(&parse(raw)).is_err(), "{raw:?}");
        }
    }

    // ── extract_game_id (UNIT-R-06) ─────────────────────────────────────────

    #[test]
    fn extract_game_id_from_json_object() {
        let raw = br#"{"gameId":"celeste"}"#;
        assert_eq!(
            extract_game_id(raw, &parse(raw)),
            Some("celeste".to_string())
        );
    }

    #[test]
    fn extract_game_id_from_json_string() {
        let raw = br#""celeste""#;
        assert_eq!(
            extract_game_id(raw, &parse(raw)),
            Some("celeste".to_string())
        );
    }

    #[test]
    fn extract_game_id_from_plain_string() {
        let raw = b"celeste";
        assert_eq!(
            extract_game_id(raw, &parse(raw)),
            Some("celeste".to_string())
        );
    }

    #[test]
    fn extract_game_id_strips_surrounding_quotes() {
        let raw = br#""celeste""#;
        // No matter which parse arm wins, the raw value should not retain
        // bracketing quotes.
        let got = extract_game_id(raw, &parse(raw));
        assert_eq!(got, Some("celeste".to_string()));
    }

    #[test]
    fn extract_game_id_empty_payload_returns_none() {
        let raw: &[u8] = b"";
        assert_eq!(extract_game_id(raw, &parse(raw)), None);
    }

    #[test]
    fn extract_game_id_object_without_id_falls_back_to_raw_payload() {
        // The function's intentional fallback: if the parsed JSON has no
        // `gameId` field AND isn't itself a string, it returns the raw
        // payload as a `Some`. The dispatch_action call site then
        // separately filters with `!is_empty() && !sentinel(...)` so
        // garbage values like this are rejected at the next step.
        let raw = br#"{"other":"value"}"#;
        assert_eq!(
            extract_game_id(raw, &parse(raw)),
            Some(r#"{"other":"value"}"#.to_string())
        );
    }

    #[test]
    fn extract_game_id_whitespace_only_payload_returns_none() {
        let raw: &[u8] = b"   \t  ";
        assert_eq!(extract_game_id(raw, &parse(raw)), None);
    }

    // ── extract_category_id (lock_category path) ────────────────────────────

    #[test]
    fn extract_category_id_from_json_object() {
        let raw = br#"{"categoryId":"arcade"}"#;
        assert_eq!(
            extract_category_id(raw, &parse(raw)),
            Some("arcade".to_string())
        );
    }

    #[test]
    fn extract_category_id_from_plain_string() {
        let raw = b"arcade";
        assert_eq!(
            extract_category_id(raw, &parse(raw)),
            Some("arcade".to_string())
        );
    }

    // ── is_only_game_clear_sentinel ─────────────────────────────────────────

    #[test]
    fn sentinel_matches_documented_strings() {
        for s in [
            "",
            "all",
            "all_games",
            "any",
            "clear",
            "reset",
            "none",
            "null",
        ] {
            assert!(
                is_only_game_clear_sentinel(s),
                "{s:?} should be treated as a clear sentinel"
            );
        }
    }

    #[test]
    fn sentinel_is_case_insensitive() {
        assert!(is_only_game_clear_sentinel("ALL"));
        assert!(is_only_game_clear_sentinel("Reset"));
        assert!(is_only_game_clear_sentinel("nONe"));
    }

    #[test]
    fn sentinel_does_not_match_real_game_ids() {
        assert!(!is_only_game_clear_sentinel("celeste"));
        assert!(!is_only_game_clear_sentinel("hollow_knight"));
        assert!(!is_only_game_clear_sentinel("allgames")); // no underscore
    }

    #[test]
    fn request_id_is_echoed_on_the_ack_only_when_sent() {
        let raw = br#"{"gameId":"celeste","requestId":"abc-123"}"#;
        let parsed = parse(raw);
        let id = extract_request_id(&parsed);
        assert_eq!(id.as_deref(), Some("abc-123"));
        // The id doesn't disturb the command's own payload.
        assert_eq!(extract_game_id(raw, &parsed).as_deref(), Some("celeste"));
        let ack = command_result_payload("only_game", true, "ok", id.as_deref());
        assert_eq!(ack["requestId"], "abc-123");

        for raw in [&b"celeste"[..], b"", br#"{"locked":true}"#, br#""celeste""#] {
            assert_eq!(extract_request_id(&parse(raw)), None);
        }
        let ack = command_result_payload("sync", true, "ok", None);
        assert!(ack.get("requestId").is_none());
        assert_eq!(ack["action"], "sync");
    }
}
