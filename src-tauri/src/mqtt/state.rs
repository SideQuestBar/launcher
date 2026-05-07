// SPDX-License-Identifier: GPL-3.0-or-later
//! State payload type, serialisation, and the publish helper.
//!
//! The shape of [`MqttStatePayload`] is an external contract — `docs/mqtt.md`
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
    /// widget visually resets to blank — without this the widget stays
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

    // Individual leaves — useful for naive subscribers that don't parse JSON.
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
