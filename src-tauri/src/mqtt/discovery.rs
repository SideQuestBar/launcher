// SPDX-License-Identifier: GPL-3.0-or-later
//! Home Assistant MQTT-Discovery configuration payloads.
//!
//! Published once per CONNACK when `mqtt.discovery: true`. The output is a
//! list of `(topic, retained payload)` pairs the network thread publishes
//! verbatim. Adding a new HA entity = adding one new `push(...)` block here.

use super::topics::Topics;
use super::{AVAILABILITY_OFFLINE, AVAILABILITY_ONLINE};
use crate::config::MqttConfig;
use crate::types::{Category, Game};
use serde_json::{json, Value};

/// Sanitise a free-form id into a token safe for HA discovery `node_id` and
/// `unique_id` slots (`[A-Za-z0-9_-]`). Anything else collapses to `_`.
fn sanitise_node_id(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Build the full set of HA-Discovery config payloads for our launcher device.
/// Returns `(topic, payload)` pairs ready to be published as retained messages.
pub(super) fn build_discovery_messages(
    cfg: &MqttConfig,
    machine_id: &str,
    topics: &Topics,
    games: &[Game],
    categories: &[Category],
) -> Vec<(String, String)> {
    let node = format!("sidelauncher_{}", sanitise_node_id(machine_id));
    let device = json!({
        "identifiers": [&node],
        "name": format!("SideLauncher ({})", machine_id),
        "manufacturer": "SideLauncher",
        "model": "Game Launcher",
        "sw_version": env!("CARGO_PKG_VERSION"),
    });

    let mut out: Vec<(String, String)> = Vec::new();

    // Helper to emit one (topic, payload) entry.
    let mut push = |component: &str, object: &str, mut cfg_obj: serde_json::Map<String, Value>| {
        cfg_obj.insert("device".to_string(), device.clone());
        cfg_obj.insert(
            "availability_topic".to_string(),
            Value::String(topics.availability.clone()),
        );
        cfg_obj.insert(
            "payload_available".to_string(),
            Value::String(AVAILABILITY_ONLINE.to_string()),
        );
        cfg_obj.insert(
            "payload_not_available".to_string(),
            Value::String(AVAILABILITY_OFFLINE.to_string()),
        );
        cfg_obj.insert(
            "unique_id".to_string(),
            Value::String(format!("{}_{}", node, object)),
        );
        let topic = format!(
            "{}/{}/{}/{}/config",
            cfg.discovery_prefix.trim_end_matches('/'),
            component,
            node,
            object
        );
        let payload = serde_json::to_string(&Value::Object(cfg_obj)).unwrap_or_default();
        out.push((topic, payload));
    };

    // --- Sensor: launcher state (also exposes the full state JSON as attributes) ---
    {
        let mut o = serde_json::Map::new();
        o.insert("name".into(), json!("Launcher state"));
        o.insert("state_topic".into(), json!(topics.state));
        o.insert("value_template".into(), json!("{{ value_json.state }}"));
        o.insert("json_attributes_topic".into(), json!(topics.state));
        o.insert("icon".into(), json!("mdi:gamepad-variant"));
        push("sensor", "state", o);
    }

    // --- Sensor: current game ---
    {
        let mut o = serde_json::Map::new();
        o.insert("name".into(), json!("Current game"));
        o.insert("state_topic".into(), json!(topics.state));
        o.insert(
            "value_template".into(),
            json!("{{ value_json.game if value_json.game else 'none' }}"),
        );
        o.insert("icon".into(), json!("mdi:controller"));
        push("sensor", "game", o);
    }

    // --- Sensor: only_game ---
    {
        let mut o = serde_json::Map::new();
        o.insert("name".into(), json!("Only-game restriction"));
        o.insert("state_topic".into(), json!(topics.state));
        o.insert(
            "value_template".into(),
            json!("{{ value_json.only_game if value_json.only_game else 'none' }}"),
        );
        o.insert("icon".into(), json!("mdi:filter"));
        push("sensor", "only_game", o);
    }

    // --- Sensor: last input (timestamp device class) ---
    {
        let mut o = serde_json::Map::new();
        o.insert("name".into(), json!("Last input"));
        o.insert("state_topic".into(), json!(topics.state));
        o.insert(
            "value_template".into(),
            json!("{{ value_json.last_input }}"),
        );
        o.insert("device_class".into(), json!("timestamp"));
        o.insert("icon".into(), json!("mdi:gesture-tap-button"));
        push("sensor", "last_input", o);
    }

    // --- Binary sensors: slideshow + in-game idle prompt ---
    for (object, name, attr) in [
        ("slideshow", "Slideshow active", "slideshow"),
        (
            "in_game_idle_prompt_active",
            "In-game idle prompt",
            "in_game_idle_prompt_active",
        ),
    ] {
        let mut o = serde_json::Map::new();
        o.insert("name".into(), json!(name));
        o.insert("state_topic".into(), json!(topics.state));
        o.insert(
            "value_template".into(),
            json!(format!("{{{{ 'ON' if value_json.{} else 'OFF' }}}}", attr)),
        );
        o.insert("payload_on".into(), json!("ON"));
        o.insert("payload_off".into(), json!("OFF"));
        o.insert("device_class".into(), json!("running"));
        push("binary_sensor", object, o);
    }

    // --- Switch: locked ---
    {
        let mut o = serde_json::Map::new();
        o.insert("name".into(), json!("Lock UI"));
        o.insert("state_topic".into(), json!(topics.state));
        o.insert(
            "value_template".into(),
            json!("{{ 'ON' if value_json.locked else 'OFF' }}"),
        );
        o.insert("command_topic".into(), json!(topics.locked_set));
        o.insert("payload_on".into(), json!("ON"));
        o.insert("payload_off".into(), json!("OFF"));
        o.insert("state_on".into(), json!("ON"));
        o.insert("state_off".into(), json!("OFF"));
        o.insert("optimistic".into(), json!(false));
        o.insert("icon".into(), json!("mdi:lock"));
        push("switch", "locked", o);
    }

    // --- Buttons: close_game, restart, reboot, shutdown ---
    // Scoped so `button` (which mut-borrows `push`) drops before we call `push` again.
    {
        let mut button = |object: &str, name: &str, icon: &str| {
            let mut o = serde_json::Map::new();
            o.insert("name".into(), json!(name));
            o.insert(
                "command_topic".into(),
                json!(format!("{}{}", topics.cmd_prefix, object)),
            );
            o.insert("icon".into(), json!(icon));
            push("button", object, o);
        };
        button("close_game", "Close game", "mdi:close-circle");
        if cfg.allow_system_actions {
            button("restart", "Restart launcher", "mdi:restart");
            button("reboot", "Reboot system", "mdi:restart-alert");
            button("shutdown", "Shutdown system", "mdi:power");
        }
    }

    // --- Select: launch a game by id ---
    // Tracks `last_launch` from the state JSON so HA can show the
    // pending launch briefly and then snap back to "" when the launcher
    // clears it after dispatch. Without `state_topic` HA holds onto its
    // last selection forever and selecting the same game twice in a row
    // doesn't fire a new command.
    if !games.is_empty() {
        let mut o = serde_json::Map::new();
        o.insert("name".into(), json!("Launch game"));
        o.insert(
            "command_topic".into(),
            json!(format!("{}launch_game", topics.cmd_prefix)),
        );
        let mut launch_opts: Vec<Value> = vec![json!("")];
        launch_opts.extend(games.iter().map(|g| json!(g.id)));
        o.insert("options".into(), Value::Array(launch_opts));
        o.insert("state_topic".into(), json!(topics.state));
        o.insert(
            "value_template".into(),
            json!("{{ value_json.last_launch if value_json.last_launch else '' }}"),
        );
        o.insert("optimistic".into(), json!(false));
        o.insert("icon".into(), json!("mdi:play-circle"));
        push("select", "launch_game", o);

        // --- Select: only_game restriction (with a 'none' option to clear) ---
        let mut o2 = serde_json::Map::new();
        o2.insert("name".into(), json!("Only-game"));
        o2.insert(
            "command_topic".into(),
            json!(format!("{}only_game", topics.cmd_prefix)),
        );
        let mut opts: Vec<Value> = vec![json!("")];
        opts.extend(games.iter().map(|g| json!(g.id)));
        o2.insert("options".into(), Value::Array(opts));
        o2.insert("state_topic".into(), json!(topics.state));
        o2.insert(
            "value_template".into(),
            json!("{{ value_json.only_game if value_json.only_game else '' }}"),
        );
        o2.insert("icon".into(), json!("mdi:filter"));
        push("select", "only_game_select", o2);

        // --- Button: explicit only_game reset ---
        let mut o3 = serde_json::Map::new();
        o3.insert("name".into(), json!("Reset only-game (show all)"));
        o3.insert(
            "command_topic".into(),
            json!(format!("{}clear_only_game", topics.cmd_prefix)),
        );
        o3.insert("icon".into(), json!("mdi:filter-off"));
        push("button", "clear_only_game", o3);
    }

    // --- Select: locked category (hides category nav, restricts the
    //     carousel to one category, with a "" option to clear) ---
    if !categories.is_empty() {
        let mut o = serde_json::Map::new();
        o.insert("name".into(), json!("Locked category"));
        o.insert(
            "command_topic".into(),
            json!(format!("{}lock_category", topics.cmd_prefix)),
        );
        let mut opts: Vec<Value> = vec![json!("")];
        opts.extend(categories.iter().map(|c| json!(c.id)));
        o.insert("options".into(), Value::Array(opts));
        o.insert("state_topic".into(), json!(topics.state));
        o.insert(
            "value_template".into(),
            json!("{{ value_json.locked_category if value_json.locked_category else '' }}"),
        );
        o.insert("icon".into(), json!("mdi:lock-pattern"));
        push("select", "locked_category", o);

        // --- Button: clear locked_category ---
        let mut o2 = serde_json::Map::new();
        o2.insert("name".into(), json!("Unlock category"));
        o2.insert(
            "command_topic".into(),
            json!(format!("{}unlock_category", topics.cmd_prefix)),
        );
        o2.insert("icon".into(), json!("mdi:lock-open-variant"));
        push("button", "unlock_category", o2);
    }

    out
}
