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

/// Full config topic for one entity.
fn config_topic(discovery_prefix: &str, component: &str, node: &str, object: &str) -> String {
    format!(
        "{}/{}/{}/{}/config",
        discovery_prefix.trim_end_matches('/'),
        component,
        node,
        object
    )
}

/// Build the full set of HA-Discovery config payloads for our launcher device.
/// Returns `(topic, payload)` pairs ready to be published as retained messages.
///
/// Pairs with an **empty payload** are withdrawals: Home Assistant deletes an
/// entity when its retained config is replaced by an empty message. One is
/// emitted for every conditionally-published entity that does not apply right
/// now, because the previous run's retained config otherwise keeps a dead
/// entity alive forever - most visibly the Reboot/Shutdown buttons, which
/// survive `allow_system_actions` being turned back off. The "Sync now"
/// button follows `remote_enabled` the same way.
pub(super) fn build_discovery_messages(
    cfg: &MqttConfig,
    machine_id: &str,
    topics: &Topics,
    games: &[Game],
    categories: &[Category],
    remote_enabled: bool,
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
    // Collected rather than pushed inline because `push` holds a mutable
    // borrow of `out` for the whole body.
    let mut withdrawals: Vec<(&str, &str)> = Vec::new();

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
        let topic = config_topic(&cfg.discovery_prefix, component, &node, object);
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
        button("easter_egg", "Easter egg", "mdi:egg-easter");
        button("slideshow", "Start slideshow", "mdi:image-multiple");
        button("sign_out", "Sign out player", "mdi:logout");
        if cfg.allow_system_actions {
            button("restart", "Restart launcher", "mdi:restart");
            button("reboot", "Reboot system", "mdi:restart-alert");
            button("shutdown", "Shutdown system", "mdi:power");
        } else {
            withdrawals.extend([
                ("button", "restart"),
                ("button", "reboot"),
                ("button", "shutdown"),
            ]);
        }
        if remote_enabled {
            button("sync", "Sync now", "mdi:cloud-sync");
        } else {
            withdrawals.push(("button", "sync"));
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
    } else {
        withdrawals.extend([
            ("select", "launch_game"),
            ("select", "only_game_select"),
            ("button", "clear_only_game"),
        ]);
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
    } else {
        withdrawals.extend([("select", "locked_category"), ("button", "unlock_category")]);
    }

    // `push`'s mutable borrow of `out` ends at its last call above.
    out.extend(withdrawals.into_iter().map(|(component, object)| {
        (
            config_topic(&cfg.discovery_prefix, component, &node, object),
            String::new(),
        )
    }));

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Launcher;

    fn mqtt_cfg(discovery_prefix: &str) -> MqttConfig {
        MqttConfig {
            host: "broker.example".into(),
            port: 1883,
            username: None,
            password: None,
            machine_id: None,
            topic_prefix: "gamestation".into(),
            qos: 1,
            discovery: true,
            discovery_prefix: discovery_prefix.into(),
            allow_system_actions: true,
            tls: None,
        }
    }

    fn sample_game(id: &str) -> Game {
        crate::types::sample_game(
            id,
            vec![Launcher::Executable {
                path: "/bin/true".into(),
                args: vec![],
                working_dir: None,
            }],
        )
    }

    fn sample_category(id: &str) -> Category {
        Category {
            id: id.into(),
            label: id.into(),
            game_ids: vec![],
            shown_options: Default::default(),
        }
    }

    fn parse_payload(payload: &str) -> serde_json::Value {
        serde_json::from_str(payload).expect("discovery payload is not valid JSON")
    }

    // MQTT-25: sanitise_node_id replaces every non-[A-Za-z0-9_-] byte with '_'.
    #[test]
    fn sanitise_node_id_replaces_unsafe_characters() {
        assert_eq!(sanitise_node_id("simple-host_01"), "simple-host_01");
        assert_eq!(sanitise_node_id("host.with.dots"), "host_with_dots");
        assert_eq!(sanitise_node_id("a/b c"), "a_b_c");
    }

    // MQTT-26: every emitted topic respects the configured discovery_prefix.
    #[test]
    fn discovery_topics_honour_configured_prefix() {
        let cfg = mqtt_cfg("homeassistant");
        let topics = Topics::new(&cfg.topic_prefix, "cab-01");
        let out = build_discovery_messages(
            &cfg,
            "cab-01",
            &topics,
            &[sample_game("celeste")],
            &[sample_category("arcade")],
            false,
        );
        assert!(!out.is_empty());
        for (topic, _) in &out {
            assert!(
                topic.starts_with("homeassistant/"),
                "expected topic {topic} to start with homeassistant/"
            );
            assert!(
                topic.ends_with("/config"),
                "expected /config suffix: {topic}"
            );
        }
    }

    // MQTT-27: custom discovery_prefix is honoured verbatim.
    #[test]
    fn custom_discovery_prefix_replaces_default() {
        let cfg = mqtt_cfg("custom/discovery");
        let topics = Topics::new(&cfg.topic_prefix, "cab-01");
        let out = build_discovery_messages(&cfg, "cab-01", &topics, &[], &[], false);
        for (topic, _) in &out {
            assert!(
                topic.starts_with("custom/discovery/"),
                "expected custom prefix on {topic}"
            );
        }
    }

    // MQTT-28: every payload carries unique_id and device.identifiers derived
    // from the machine_id (sanitised + sidelauncher_ prefix).
    #[test]
    fn payload_unique_id_and_device_derive_from_machine_id() {
        let cfg = mqtt_cfg("homeassistant");
        let topics = Topics::new(&cfg.topic_prefix, "machine.id-1");
        let out = build_discovery_messages(
            &cfg,
            "machine.id-1",
            &topics,
            &[sample_game("g")],
            &[],
            false,
        );
        let expected_node = "sidelauncher_machine_id-1";
        for (_, payload) in out.iter().filter(|(_, p)| !p.is_empty()) {
            let v = parse_payload(payload);
            let unique_id = v
                .get("unique_id")
                .and_then(|s| s.as_str())
                .expect("unique_id missing");
            assert!(
                unique_id.starts_with(expected_node),
                "unique_id {unique_id} should start with {expected_node}"
            );
            let ids = v
                .get("device")
                .and_then(|d| d.get("identifiers"))
                .and_then(|i| i.as_array())
                .expect("device.identifiers missing");
            assert_eq!(ids.len(), 1);
            assert_eq!(ids[0].as_str(), Some(expected_node));
        }
    }

    // MQTT-29: sensor / switch / button payloads route their state_topic
    // and/or command_topic through the configured Topics.
    #[test]
    fn payloads_route_through_topics_struct() {
        let cfg = mqtt_cfg("homeassistant");
        let topics = Topics::new("gamestation", "host");
        let out = build_discovery_messages(
            &cfg,
            "host",
            &topics,
            &[sample_game("celeste")],
            &[sample_category("arcade")],
            false,
        );

        // Locate the locked switch config - it must point at `locked/set` as
        // its command_topic.
        let switch_payload = out
            .iter()
            .find(|(t, _)| t.contains("/switch/") && t.ends_with("locked/config"))
            .map(|(_, p)| parse_payload(p))
            .expect("locked switch entry missing");
        assert_eq!(
            switch_payload
                .get("command_topic")
                .and_then(|s| s.as_str())
                .unwrap(),
            topics.locked_set
        );
        assert_eq!(
            switch_payload
                .get("state_topic")
                .and_then(|s| s.as_str())
                .unwrap(),
            topics.state
        );

        // The launch_game select fans out games[].id options under
        // `<cmd_prefix>launch_game`.
        let launch_select = out
            .iter()
            .find(|(t, _)| t.contains("/select/") && t.ends_with("launch_game/config"))
            .map(|(_, p)| parse_payload(p))
            .expect("launch_game select missing");
        assert_eq!(
            launch_select
                .get("command_topic")
                .and_then(|s| s.as_str())
                .unwrap(),
            format!("{}launch_game", topics.cmd_prefix)
        );
    }

    /// Payload published for `object` under `component`, or `None` if the
    /// entity was not addressed at all.
    fn entry<'a>(out: &'a [(String, String)], component: &str, object: &str) -> Option<&'a String> {
        let suffix = format!("/{component}/sidelauncher_host/{object}/config");
        out.iter()
            .find(|(t, _)| t.ends_with(&suffix))
            .map(|(_, p)| p)
    }

    // MQTT-30: with no games and no categories the optional selects/buttons
    // carry no config - they are actively withdrawn (empty retained payload)
    // so a config left behind by an earlier run disappears from HA.
    #[test]
    fn empty_games_and_categories_withdraw_optional_entries() {
        let cfg = mqtt_cfg("homeassistant");
        let topics = Topics::new(&cfg.topic_prefix, "host");
        let out = build_discovery_messages(&cfg, "host", &topics, &[], &[], false);
        for (component, object) in [
            ("select", "launch_game"),
            ("select", "only_game_select"),
            ("button", "clear_only_game"),
            ("select", "locked_category"),
            ("button", "unlock_category"),
        ] {
            assert_eq!(
                entry(&out, component, object).map(String::as_str),
                Some(""),
                "{component}/{object} should be withdrawn with an empty payload"
            );
        }
    }

    // MQTT-30b: once games and categories exist those same entities are
    // published with a real config instead of a withdrawal.
    #[test]
    fn optional_entries_are_published_when_they_apply() {
        let cfg = mqtt_cfg("homeassistant");
        let topics = Topics::new(&cfg.topic_prefix, "host");
        let out = build_discovery_messages(
            &cfg,
            "host",
            &topics,
            &[sample_game("celeste")],
            &[sample_category("arcade")],
            false,
        );
        for (component, object) in [
            ("select", "launch_game"),
            ("select", "only_game_select"),
            ("button", "clear_only_game"),
            ("select", "locked_category"),
            ("button", "unlock_category"),
        ] {
            let payload = entry(&out, component, object)
                .unwrap_or_else(|| panic!("{component}/{object} missing"));
            assert!(
                !payload.is_empty(),
                "{component}/{object} should carry a config, not a withdrawal"
            );
        }
    }

    // MQTT-31: when allow_system_actions=false, the system buttons (restart,
    // reboot, shutdown) carry no config; they are withdrawn so a retained
    // config from a run with the flag enabled cannot outlive it.
    #[test]
    fn allow_system_actions_false_withdraws_system_buttons() {
        let mut cfg = mqtt_cfg("homeassistant");
        cfg.allow_system_actions = false;
        let topics = Topics::new(&cfg.topic_prefix, "host");
        let out = build_discovery_messages(&cfg, "host", &topics, &[], &[], false);
        for object in ["restart", "reboot", "shutdown"] {
            assert_eq!(
                entry(&out, "button", object).map(String::as_str),
                Some(""),
                "button/{object} should be withdrawn with an empty payload"
            );
        }
    }

    // MQTT-31b: with the flag on, the same buttons carry a real config.
    #[test]
    fn allow_system_actions_true_publishes_system_buttons() {
        let cfg = mqtt_cfg("homeassistant");
        let topics = Topics::new(&cfg.topic_prefix, "host");
        let out = build_discovery_messages(&cfg, "host", &topics, &[], &[], false);
        for object in ["restart", "reboot", "shutdown"] {
            let payload =
                entry(&out, "button", object).unwrap_or_else(|| panic!("button/{object} missing"));
            assert!(!payload.is_empty());
        }
    }
}

#[cfg(test)]
mod remote_tests {
    use super::*;

    fn cfg() -> MqttConfig {
        MqttConfig {
            host: "broker.example".into(),
            port: 1883,
            username: None,
            password: None,
            machine_id: None,
            topic_prefix: "gamestation".into(),
            qos: 1,
            discovery: true,
            discovery_prefix: "homeassistant".into(),
            allow_system_actions: false,
            tls: None,
        }
    }

    fn sync_entry(out: &[(String, String)]) -> Option<&String> {
        out.iter()
            .find(|(t, _)| t == "homeassistant/button/sidelauncher_host/sync/config")
            .map(|(_, p)| p)
    }

    // MQTT-38: the "Sync now" button exists only while remote management is
    // enabled, and is withdrawn otherwise.
    #[test]
    fn sync_button_follows_remote_enabled() {
        let topics = Topics::new("gamestation", "host");
        let on = build_discovery_messages(&cfg(), "host", &topics, &[], &[], true);
        let payload: serde_json::Value =
            serde_json::from_str(sync_entry(&on).expect("sync button")).unwrap();
        assert_eq!(payload["command_topic"], "gamestation/host/cmd/sync");

        let off = build_discovery_messages(&cfg(), "host", &topics, &[], &[], false);
        assert_eq!(sync_entry(&off).map(String::as_str), Some(""));
    }
}
