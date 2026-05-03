// SPDX-License-Identifier: GPL-3.0-or-later
//! State payload type, serialisation, and the publish helper.
//!
//! The shape of [`MqttStatePayload`] is an external contract - `docs/mqtt.md`
//! and any Home Assistant / dashboard subscriber depend on the exact field
//! names. Adding a field is fine; renaming or removing one is a breaking
//! change. Tests in `docs/TEST_PLAN.md` § 6 pin the JSON schema.

use super::lock_or_recover;
use super::topics::Topics;
use crate::mqtt_state::SharedLauncherState;
use crate::types::LauncherStatus;
use rumqttc::{Client, QoS};
use serde::Serialize;

/// Snake-cased JSON payload published to the retained `state` topic and
/// consumed by external subscribers.
#[derive(Serialize, Clone)]
pub(super) struct MqttStatePayload {
    pub state: String,
    pub game: Option<String>,
    pub last_input: String,
    pub locked: bool,
    pub only_game: Option<String>,
    /// When set, the launcher hides category navigation and only shows
    /// games in this category. Cleared via `unlock_category` or an empty
    /// `lock_category` payload.
    pub locked_category: Option<String>,
    /// Last `launch_game` request received via MQTT. Set briefly during
    /// dispatch and cleared right after, so HA's launch-game select
    /// widget visually resets to blank - without this the widget stays
    /// stuck on the last-launched id.
    pub last_launch: Option<String>,
    /// True when the idle screensaver / game slideshow is currently on screen.
    /// Implies `state == "idle"` (no game running, no menu, etc.).
    pub slideshow: bool,
    /// True when the in-game "still there?" auto-close prompt is visible.
    /// Implies a game is running (`state == "overlay"`) and the launcher is
    /// in the foreground waiting for the user to confirm or be auto-closed.
    pub in_game_idle_prompt_active: bool,
}

/// Snapshot the shared cross-thread state into a payload ready to publish.
pub(super) fn build_state_payload(shared: &SharedLauncherState) -> MqttStatePayload {
    let status = lock_or_recover(&shared.launcher_status).clone();
    let game = lock_or_recover(&shared.current_game_id).clone();
    let last_input = lock_or_recover(&shared.last_input).to_rfc3339();
    let locked = *lock_or_recover(&shared.locked);
    let only_game = lock_or_recover(&shared.only_game_id).clone();
    let locked_category = lock_or_recover(&shared.locked_category_id).clone();
    let last_launch = lock_or_recover(&shared.last_launch_request).clone();
    let slideshow = *lock_or_recover(&shared.slideshow_active);
    let in_game_idle_prompt_active = *lock_or_recover(&shared.in_game_idle_prompt_active);

    let state_str = match status {
        LauncherStatus::Idle => "idle",
        LauncherStatus::Menu => "menu",
        LauncherStatus::PreLaunching => "pre-launching",
        LauncherStatus::Launching => "launching",
        LauncherStatus::Playing => "playing",
        LauncherStatus::Overlay => "overlay",
        LauncherStatus::Exiting => "exiting",
    };

    MqttStatePayload {
        state: state_str.to_string(),
        game,
        last_input,
        locked,
        only_game,
        locked_category,
        last_launch,
        slideshow,
        in_game_idle_prompt_active,
    }
}

/// Publish the JSON state, individual leaf topics, and (idempotent) availability.
pub(super) fn publish_state(
    client: &Client,
    topics: &Topics,
    qos: QoS,
    payload: &MqttStatePayload,
) -> Result<(), rumqttc::ClientError> {
    let json = serde_json::to_string(payload).unwrap_or_else(|_| "{}".to_string());
    client.publish(&topics.state, qos, true, json)?;

    // Individual leaves - useful for naive subscribers that don't parse JSON.
    let leaves: [(String, String); 9] = [
        (
            format!("{}state", topics.state_prefix),
            payload.state.clone(),
        ),
        (
            format!("{}game", topics.state_prefix),
            payload.game.clone().unwrap_or_default(),
        ),
        (
            format!("{}last_input", topics.state_prefix),
            payload.last_input.clone(),
        ),
        (
            format!("{}locked", topics.state_prefix),
            if payload.locked { "ON" } else { "OFF" }.into(),
        ),
        (
            format!("{}only_game", topics.state_prefix),
            payload.only_game.clone().unwrap_or_default(),
        ),
        (
            format!("{}locked_category", topics.state_prefix),
            payload.locked_category.clone().unwrap_or_default(),
        ),
        (
            format!("{}last_launch", topics.state_prefix),
            payload.last_launch.clone().unwrap_or_default(),
        ),
        (
            format!("{}slideshow", topics.state_prefix),
            if payload.slideshow { "ON" } else { "OFF" }.into(),
        ),
        (
            format!("{}in_game_idle_prompt_active", topics.state_prefix),
            if payload.in_game_idle_prompt_active {
                "ON"
            } else {
                "OFF"
            }
            .into(),
        ),
    ];
    for (t, v) in leaves {
        client.publish(t, qos, true, v)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Utc};
    use std::sync::Arc;

    fn shared_with(
        status: LauncherStatus,
        game_id: Option<&str>,
        locked: bool,
        only_game: Option<&str>,
        locked_category: Option<&str>,
        last_launch: Option<&str>,
        slideshow: bool,
        in_game_idle_prompt_active: bool,
    ) -> Arc<SharedLauncherState> {
        let (tx, _rx) = std::sync::mpsc::channel();
        let shared = SharedLauncherState::new(tx);
        *shared.launcher_status.lock().unwrap() = status;
        *shared.current_game_id.lock().unwrap() = game_id.map(String::from);
        *shared.last_input.lock().unwrap() = Utc.with_ymd_and_hms(2026, 5, 23, 12, 0, 0).unwrap();
        *shared.locked.lock().unwrap() = locked;
        *shared.only_game_id.lock().unwrap() = only_game.map(String::from);
        *shared.locked_category_id.lock().unwrap() = locked_category.map(String::from);
        *shared.last_launch_request.lock().unwrap() = last_launch.map(String::from);
        *shared.slideshow_active.lock().unwrap() = slideshow;
        *shared.in_game_idle_prompt_active.lock().unwrap() = in_game_idle_prompt_active;
        shared
    }

    // MQTT-32: build_state_payload snapshots every cross-thread field into
    // the externally-visible JSON shape consumers depend on.
    #[test]
    fn build_state_payload_snapshots_all_fields() {
        let shared = shared_with(
            LauncherStatus::Playing,
            Some("celeste"),
            true,
            Some("hk"),
            Some("arcade"),
            Some("celeste"),
            false,
            true,
        );
        let payload = build_state_payload(&shared);
        assert_eq!(payload.state, "playing");
        assert_eq!(payload.game.as_deref(), Some("celeste"));
        assert!(payload.locked);
        assert_eq!(payload.only_game.as_deref(), Some("hk"));
        assert_eq!(payload.locked_category.as_deref(), Some("arcade"));
        assert_eq!(payload.last_launch.as_deref(), Some("celeste"));
        assert!(!payload.slideshow);
        assert!(payload.in_game_idle_prompt_active);
        // last_input is RFC3339 serialised - must contain the date.
        assert!(payload.last_input.starts_with("2026-05-23"));
    }

    // MQTT-32 (cont'd): every LauncherStatus variant maps to a stable snake-
    // cased string so external subscribers can pattern-match by literal.
    #[test]
    fn launcher_status_maps_to_snake_strings() {
        for (status, expected) in [
            (LauncherStatus::Idle, "idle"),
            (LauncherStatus::Menu, "menu"),
            (LauncherStatus::PreLaunching, "pre-launching"),
            (LauncherStatus::Launching, "launching"),
            (LauncherStatus::Playing, "playing"),
            (LauncherStatus::Overlay, "overlay"),
            (LauncherStatus::Exiting, "exiting"),
        ] {
            let shared = shared_with(status, None, false, None, None, None, false, false);
            let payload = build_state_payload(&shared);
            assert_eq!(payload.state, expected);
        }
    }

    // MQTT-33: the JSON serialisation must contain every documented snake_case
    // field - adding or renaming a field is an external breaking change.
    #[test]
    fn payload_json_shape_is_pinned() {
        let shared = shared_with(
            LauncherStatus::Idle,
            None,
            false,
            None,
            None,
            None,
            false,
            false,
        );
        let payload = build_state_payload(&shared);
        let v = serde_json::to_value(&payload).unwrap();
        for field in [
            "state",
            "game",
            "last_input",
            "locked",
            "only_game",
            "locked_category",
            "last_launch",
            "slideshow",
            "in_game_idle_prompt_active",
        ] {
            assert!(
                v.get(field).is_some(),
                "serialised payload should include `{field}`"
            );
        }
    }

    // MQTT-33b: the per-field publish helper builds `state/<field>` leaf topic
    // strings under the configured Topics prefix. Asserting the names here
    // pins the contract without spinning up an actual MQTT client.
    #[test]
    fn per_field_leaf_topic_names_match_state_prefix() {
        let t = Topics::new("gamestation", "cab-01");
        for field in [
            "state",
            "game",
            "last_input",
            "locked",
            "only_game",
            "locked_category",
            "last_launch",
            "slideshow",
            "in_game_idle_prompt_active",
        ] {
            let leaf = format!("{}{}", t.state_prefix, field);
            assert_eq!(leaf, format!("gamestation/cab-01/state/{}", field));
        }
    }

    // lock_or_recover: a poisoned mutex must still yield a usable guard
    // instead of panicking. Drives the MQTT thread's defensive locking
    // pattern that lets a state mutex poisoned by an unrelated panic still
    // serve the network loop.
    #[test]
    fn lock_or_recover_recovers_from_poisoned_mutex() {
        use std::sync::Mutex;
        let m = Arc::new(Mutex::new(0_u32));
        let mc = Arc::clone(&m);
        // Force a poison by panicking inside a guard scope.
        let _ = std::thread::spawn(move || {
            let mut guard = mc.lock().unwrap();
            *guard = 7;
            panic!("intentional poison");
        })
        .join();
        assert!(m.is_poisoned());

        let mut guard = lock_or_recover(&m);
        // The recovered guard exposes the last value the poisoner wrote
        // before unwinding (7), proving lock_or_recover actually surfaced the
        // inner data instead of panicking on the PoisonError.
        assert_eq!(*guard, 7);
        *guard = 42;
        drop(guard);
        // And a fresh recover still observes the post-recovery mutation.
        assert_eq!(*lock_or_recover(&m), 42);
    }
}
