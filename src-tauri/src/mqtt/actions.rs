// SPDX-License-Identifier: GPL-3.0-or-later
//! Inbound-message routing and per-action handlers.
//!
//! Each MQTT message lands in [`handle_message`], which figures out the
//! action verb based on the topic + payload and forwards to
//! [`dispatch_action`]. The big match in `dispatch_action` is the canonical
//! list of supported actions; the test plan in `docs/TEST_PLAN.md` § 6.2
//! pins the verb table.
//!
//! All side-effecting system actions (`restart`, `reboot`, `shutdown`) go
//! through the [`crate::effects::ActionEffects`] trait so unit tests can
//! verify dispatch without rebooting the machine.

use super::lock_or_recover;
use super::parse_qos;
use super::topics::Topics;
use crate::config::{MqttConfig, RunnersConfig};
use crate::effects::ActionEffects;
use crate::game_process::GameProcessManager;
use crate::mqtt_state::SharedLauncherState;
use crate::types::{Game, LauncherStatus, LockChangedPayload, OnlyGameChangedPayload};
use rumqttc::Client;
use serde_json::{json, Value};
use std::sync::Arc;
use tauri::Emitter;

/// Try to extract a `gameId` from various command payload shapes:
/// - JSON object `{"gameId":"...","action":"..."}` (combined-action ingress)
/// - JSON object `{"gameId":"..."}` (per-command topic)
/// - JSON string `"celeste"` (per-command topic)
/// - Plain string `celeste` (per-command topic, what HA `select` sends)
fn extract_game_id(payload: &[u8], parsed: &Option<Value>) -> Option<String> {
    if let Some(v) = parsed {
        if let Some(s) = v.get("gameId").and_then(|x| x.as_str()) {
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

#[allow(clippy::too_many_arguments)]
pub(super) fn dispatch_action(
    action: &str,
    parsed: &Option<Value>,
    raw_payload: &[u8],
    shared: &Arc<SharedLauncherState>,
    app_handle: &tauri::AppHandle,
    games: &[Game],
    game_process: &Arc<GameProcessManager>,
    runners: &Arc<RunnersConfig>,
    cfg: &MqttConfig,
    client: &Client,
    topics: &Topics,
    effects: &dyn ActionEffects,
) {
    log::info!("MQTT action: {}", action);

    let publish_result = |action: &str, ok: bool, message: &str| {
        let payload = json!({
            "action": action,
            "ok": ok,
            "message": message,
        });
        if let Ok(s) = serde_json::to_string(&payload) {
            // try_publish (non-blocking) — `dispatch_action` runs on the network
            // thread that drives the eventloop. A blocking `publish` here could
            // deadlock if the request queue is saturated. Dropping an ack on a
            // full queue is acceptable.
            if let Err(e) = client.try_publish(&topics.cmd_result, parse_qos(cfg.qos), false, s) {
                log::debug!("MQTT cmd_result drop ({}): {}", action, e);
            }
        }
    };

    match action {
        "restart" => {
            if !cfg.allow_system_actions {
                log::warn!("MQTT: restart blocked (allow_system_actions=false)");
                publish_result(action, false, "blocked: allow_system_actions=false");
                return;
            }
            publish_result(action, true, "restarting launcher");
            effects.restart_launcher();
        }
        "reboot" => {
            if !cfg.allow_system_actions {
                log::warn!("MQTT: reboot blocked (allow_system_actions=false)");
                publish_result(action, false, "blocked: allow_system_actions=false");
                return;
            }
            effects.reboot_system();
            publish_result(action, true, "system reboot requested");
        }
        "shutdown" => {
            if !cfg.allow_system_actions {
                log::warn!("MQTT: shutdown blocked (allow_system_actions=false)");
                publish_result(action, false, "blocked: allow_system_actions=false");
                return;
            }
            effects.shutdown_system();
            publish_result(action, true, "system shutdown requested");
        }
        "lock" | "lock_toggle" => {
            let new_locked = {
                let mut lock = lock_or_recover(&shared.locked);
                *lock = !*lock;
                *lock
            };
            shared.trigger_publish();
            let _ = app_handle.emit("lock_changed", LockChangedPayload { locked: new_locked });
            publish_result("lock", true, if new_locked { "locked" } else { "unlocked" });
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
                    {
                        let mut lock = lock_or_recover(&shared.locked);
                        *lock = target;
                    }
                    shared.trigger_publish();
                    let _ = app_handle.emit("lock_changed", LockChangedPayload { locked: target });
                    publish_result("lock_set", true, if target { "locked" } else { "unlocked" });
                }
                None => publish_result("lock_set", false, "missing/invalid payload"),
            }
        }
        "close_game" => {
            shared.set_status(LauncherStatus::Exiting);
            match game_process.stop() {
                Ok(_) => publish_result(action, true, "stop requested"),
                Err(e) => {
                    log::warn!("MQTT close_game failed: {}", e);
                    publish_result(action, false, &e.to_string());
                }
            }
        }
        "launch_game" => {
            let game_id = match extract_game_id(raw_payload, parsed) {
                Some(id) if !id.is_empty() => id,
                _ => {
                    log::warn!("MQTT launch_game: missing gameId");
                    publish_result(action, false, "missing gameId");
                    return;
                }
            };
            match games.iter().find(|g| g.id == game_id) {
                Some(game) => {
                    shared.set_status(LauncherStatus::Launching);
                    if let Err(e) = game_process.launch(
                        &game.launcher,
                        &game_id,
                        app_handle.clone(),
                        Arc::clone(shared),
                        runners,
                    ) {
                        log::warn!("MQTT launch_game failed: {}", e);
                        publish_result(action, false, &e.to_string());
                    } else {
                        publish_result(action, true, &format!("launching {}", game_id));
                    }
                }
                None => {
                    log::warn!("MQTT launch_game: game '{}' not found", game_id);
                    publish_result(action, false, &format!("unknown gameId '{}'", game_id));
                }
            }
        }
        "only_game" => {
            // Same payload semantics as before: missing gameId clears, repeated id toggles off.
            let requested_id = extract_game_id(raw_payload, parsed).filter(|s| !s.is_empty());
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
                action,
                true,
                &format!("only_game={}", new_only.as_deref().unwrap_or("(cleared)")),
            );
        }
        _ => {
            log::warn!("MQTT: unknown action '{}'", action);
            publish_result(action, false, "unknown action");
        }
    }
}

/// Handle an inbound message. Decides whether it's the combined `action`
/// topic or one of the per-command topics, then forwards to `dispatch_action`.
#[allow(clippy::too_many_arguments)]
pub(super) fn handle_message(
    topic: &str,
    payload: &[u8],
    shared: &Arc<SharedLauncherState>,
    app_handle: &tauri::AppHandle,
    games: &[Game],
    game_process: &Arc<GameProcessManager>,
    runners: &Arc<RunnersConfig>,
    cfg: &MqttConfig,
    client: &Client,
    topics: &Topics,
    effects: &dyn ActionEffects,
) {
    let parsed: Option<Value> = serde_json::from_slice(payload).ok();

    let action: String = if topic == topics.action {
        match parsed
            .as_ref()
            .and_then(|v| v.get("action").and_then(|a| a.as_str()))
        {
            Some(a) => a.to_string(),
            None => {
                log::warn!("MQTT: action topic message without 'action' field");
                return;
            }
        }
    } else if topic == topics.locked_set {
        "lock_set".to_string()
    } else if let Some(suffix) = topic.strip_prefix(&topics.cmd_prefix) {
        suffix.to_string()
    } else {
        log::warn!("MQTT: unhandled message on topic '{}'", topic);
        return;
    };

    dispatch_action(
        &action,
        &parsed,
        payload,
        shared,
        app_handle,
        games,
        game_process,
        runners,
        cfg,
        client,
        topics,
        effects,
    );
}
