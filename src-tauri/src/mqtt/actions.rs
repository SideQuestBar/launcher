// SPDX-License-Identifier: GPL-3.0-or-later
//! Inbound-message routing and per-action handlers.
//!
//! Each MQTT message lands in [`handle_message`], which figures out the
//! action verb based on the topic + payload and forwards to
//! [`dispatch_action`]. The big match in `dispatch_action` is the canonical
//! list of supported actions; the test plan in `docs/TEST_PLAN.md` § 5.3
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
use crate::types::{
    Category, Game, LauncherStatus, LockChangedPayload, LockedCategoryChangedPayload,
    OnlyGameChangedPayload,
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

fn extract_game_id(payload: &[u8], parsed: &Option<Value>) -> Option<String> {
    extract_id(payload, parsed, "gameId")
}

/// Sentinel strings on the `only_game` topic that explicitly clear the
/// restriction, in addition to an empty payload.
fn is_only_game_clear_sentinel(s: &str) -> bool {
    matches!(
        s.to_lowercase().as_str(),
        "" | "all" | "all_games" | "any" | "clear" | "reset" | "none" | "null"
    )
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

    let publish_result = |action: &str, ok: bool, message: &str| {
        let payload = json!({
            "action": action,
            "ok": ok,
            "message": message,
        });
        if let Ok(s) = serde_json::to_string(&payload) {
            // try_publish (non-blocking) - `dispatch_action` runs on the network
            // thread that drives the eventloop. A blocking `publish` here could
            // deadlock if the request queue is saturated. Dropping an ack on a
            // full queue is acceptable.
            if let Err(e) = client.try_publish(&topics.cmd_result, parse_qos(cfg.qos), false, s) {
                log::debug!("MQTT cmd_result drop ({}): {}", action, e);
            }
        }
    };

    match action {
        "restart" | "reboot" | "shutdown" => {
            run_system_action(action, cfg.allow_system_actions, effects, &publish_result);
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
            // Reset helper: clears `last_launch_request` and republishes
            // state so HA's launch-game select widget snaps back to blank.
            // Called on every exit path of this branch (success, missing
            // payload, unknown game, spawn error) so the widget can never
            // get stuck holding a stale value.
            let reset_launch_request = || {
                {
                    let mut last = lock_or_recover(&shared.last_launch_request);
                    *last = None;
                }
                shared.trigger_publish();
            };

            let game_id = match extract_game_id(raw_payload, parsed) {
                Some(id) if !id.is_empty() => id,
                _ => {
                    log::warn!("MQTT launch_game: missing gameId");
                    publish_result(action, false, "missing gameId");
                    reset_launch_request();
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

            // Always reset - even on failure, HA shouldn't think the
            // selection is still pending.
            reset_launch_request();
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
                publish_result(action, false, &format!("unknown gameId '{}'", req));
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
                action,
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
                action,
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
                publish_result(action, false, &format!("unknown categoryId '{}'", req));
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
                action,
                true,
                &format!(
                    "locked_category={}",
                    new_locked.as_deref().unwrap_or("(cleared)")
                ),
            );
        }
        "easter_egg" => {
            let _ = app_handle.emit("easter_egg_triggered", ());
            publish_result(action, true, "easter egg triggered");
        }
        "slideshow" | "start_slideshow" => {
            let _ = app_handle.emit("slideshow_triggered", ());
            publish_result(action, true, "slideshow triggered");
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
                action,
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
            publish_result(action, false, "unknown action");
        }
    }
}

fn extract_category_id(payload: &[u8], parsed: &Option<Value>) -> Option<String> {
    extract_id(payload, parsed, "categoryId")
}

/// Gate and run one of the three destructive system verbs. Factored out of
/// `dispatch_action` (which needs an `AppHandle` and a live MQTT client) so
/// the verb table is unit-testable with a `RecordingEffects` fake.
///
/// Ordering matters for `restart`: the ack must be published *before*
/// calling [`ActionEffects::restart_launcher`], because the production impl
/// never returns.
fn run_system_action(
    action: &str,
    allowed: bool,
    effects: &dyn ActionEffects,
    publish_result: &dyn Fn(&str, bool, &str),
) {
    if !allowed {
        log::warn!("MQTT: {action} blocked (allow_system_actions=false)");
        publish_result(action, false, "blocked: allow_system_actions=false");
        return;
    }
    match action {
        "restart" => {
            publish_result(action, true, "restarting launcher");
            effects.restart_launcher();
        }
        "reboot" => {
            effects.reboot_system();
            publish_result(action, true, "system reboot requested");
        }
        "shutdown" => {
            effects.shutdown_system();
            publish_result(action, true, "system shutdown requested");
        }
        other => {
            log::error!("run_system_action called with non-system verb '{other}'");
            publish_result(other, false, "unknown action");
        }
    }
}

/// Handle an inbound message. Resolves the action verb from the topic
/// (either the HA-style `locked/set` switch or one of the per-command
/// `cmd/<verb>` topics) and forwards to `dispatch_action`.
#[allow(clippy::too_many_arguments)]
pub(super) fn handle_message(
    topic: &str,
    payload: &[u8],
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
    let parsed: Option<Value> = serde_json::from_slice(payload).ok();

    let action: String = if topic == topics.locked_set {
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

    // ── run_system_action (UNIT-R-18) ───────────────────────────────────────

    #[test]
    fn system_actions_route_to_matching_effects() {
        let fx = crate::effects::RecordingEffects::new();
        let acks = std::sync::Mutex::new(Vec::<(String, bool)>::new());
        let publish = |a: &str, ok: bool, _m: &str| acks.lock().unwrap().push((a.to_string(), ok));

        run_system_action("reboot", true, &fx, &publish);
        run_system_action("shutdown", true, &fx, &publish);
        run_system_action("restart", true, &fx, &publish);

        assert_eq!(
            fx.snapshot(),
            vec!["reboot_system", "shutdown_system", "restart_launcher"]
        );
        let acks = acks.lock().unwrap();
        assert_eq!(acks.len(), 3);
        assert!(acks.iter().all(|(_, ok)| *ok));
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
            fn reboot_system(&self) {}
            fn shutdown_system(&self) {}
        }
        let log = std::sync::Mutex::new(Vec::new());
        let fx = OrderedEffects(&log);
        let publish = |_: &str, _: bool, _: &str| log.lock().unwrap().push("ack");
        run_system_action("restart", true, &fx, &publish);
        assert_eq!(*log.lock().unwrap(), vec!["ack", "effect"]);
    }

    #[test]
    fn system_actions_blocked_when_not_allowed() {
        let fx = crate::effects::RecordingEffects::new();
        let publish = |_: &str, ok: bool, m: &str| {
            assert!(!ok);
            assert!(m.contains("allow_system_actions"));
        };
        run_system_action("restart", false, &fx, &publish);
        run_system_action("reboot", false, &fx, &publish);
        run_system_action("shutdown", false, &fx, &publish);
        assert!(fx.snapshot().is_empty());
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
}
