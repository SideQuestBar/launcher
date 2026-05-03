// SPDX-License-Identifier: GPL-3.0-or-later
//! Resolved MQTT topic strings for a given (`topic_prefix`, `machine_id`) pair.
//!
//! Built once per [`super::spawn_mqtt_thread`] invocation and cloned freely
//! into the network thread, the action handlers, and the discovery payload
//! builder. Centralising the formats here means a topic schema change ripples
//! through one place.

/// Every topic the launcher publishes or subscribes to. All topics live
/// under `<topic_prefix>/<machine_id>/...`.
#[derive(Clone)]
pub(super) struct Topics {
    /// Retained JSON state - primary publish target.
    pub state: String,
    /// Prefix for per-leaf state topics (`state/state`, `state/game`, etc.).
    pub state_prefix: String,
    /// Retained `online` / `offline` (LWT-driven).
    pub availability: String,
    /// Per-command topic prefix; the verb is appended (`cmd/launch_game`, …).
    pub cmd_prefix: String,
    /// Wildcard subscription that captures every per-command topic.
    pub cmd_wildcard: String,
    /// HA-style switch ingress for the lock state.
    pub locked_set: String,
    /// Non-retained acknowledgement topic for command results.
    pub cmd_result: String,
}

/// Reject a topic component that would silently break every topic built from
/// it. `+` / `#` are subscription wildcards: `machine_id: "+"` subscribes to
/// *every* machine's command topics while `strip_prefix(cmd_prefix)` then
/// matches nothing, so all commands are warn-dropped. A `/` inside
/// `machine_id` shifts every level of the schema by one for the same effect.
/// `/` is legal in `topic_prefix`, which is documented as a multi-level path.
pub(super) fn validate_topic_component(
    label: &str,
    value: &str,
    allow_slash: bool,
) -> Result<(), String> {
    if value.trim().is_empty() {
        return Err(format!("{label} must not be empty"));
    }
    for (bad, what) in [
        ('+', "single-level wildcard"),
        ('#', "multi-level wildcard"),
    ] {
        if value.contains(bad) {
            return Err(format!(
                "{label} '{value}' contains '{bad}' (MQTT {what}) - topics must be literal"
            ));
        }
    }
    if value.contains('\0') {
        return Err(format!("{label} '{value}' contains a NUL byte"));
    }
    if !allow_slash && value.contains('/') {
        return Err(format!(
            "{label} '{value}' contains '/' - that would shift every topic level"
        ));
    }
    Ok(())
}

impl Topics {
    pub(super) fn new(prefix: &str, machine_id: &str) -> Self {
        let base = format!("{}/{}", prefix, machine_id);
        Self {
            state: format!("{}/state", base),
            state_prefix: format!("{}/state/", base),
            availability: format!("{}/availability", base),
            cmd_prefix: format!("{}/cmd/", base),
            cmd_wildcard: format!("{}/cmd/+", base),
            locked_set: format!("{}/locked/set", base),
            cmd_result: format!("{}/cmd_result", base),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topics_compose_from_prefix_and_machine_id() {
        let t = Topics::new("gamestation", "cab-01");
        assert_eq!(t.state, "gamestation/cab-01/state");
        assert_eq!(t.state_prefix, "gamestation/cab-01/state/");
        assert_eq!(t.availability, "gamestation/cab-01/availability");
        assert_eq!(t.cmd_prefix, "gamestation/cab-01/cmd/");
        assert_eq!(t.cmd_wildcard, "gamestation/cab-01/cmd/+");
        assert_eq!(t.locked_set, "gamestation/cab-01/locked/set");
        assert_eq!(t.cmd_result, "gamestation/cab-01/cmd_result");
    }

    #[test]
    fn topics_honour_custom_prefix() {
        let t = Topics::new("custom/path", "host123");
        assert_eq!(t.state, "custom/path/host123/state");
        assert_eq!(t.cmd_wildcard, "custom/path/host123/cmd/+");
    }

    // MQTT-34: wildcards and separators in machine_id / topic_prefix are
    // rejected at startup instead of producing broken subscriptions.
    #[test]
    fn validate_rejects_wildcards_in_either_component() {
        for bad in ["+", "#", "cab+01", "cab#", "a/+/b"] {
            assert!(
                validate_topic_component("machine_id", bad, false).is_err(),
                "{bad:?} should be rejected as machine_id"
            );
            assert!(
                validate_topic_component("mqtt.topic_prefix", bad, true).is_err(),
                "{bad:?} should be rejected as topic_prefix"
            );
        }
    }

    #[test]
    fn validate_rejects_slash_only_in_machine_id() {
        assert!(validate_topic_component("machine_id", "cab/01", false).is_err());
        assert!(validate_topic_component("mqtt.topic_prefix", "custom/path", true).is_ok());
    }

    #[test]
    fn validate_rejects_empty_and_nul() {
        assert!(validate_topic_component("machine_id", "", false).is_err());
        assert!(validate_topic_component("machine_id", "   ", false).is_err());
        assert!(validate_topic_component("machine_id", "cab\u{0}01", false).is_err());
    }

    #[test]
    fn validate_accepts_ordinary_values() {
        assert!(validate_topic_component("machine_id", "cab-01", false).is_ok());
        assert!(validate_topic_component("machine_id", "cab_01.local", false).is_ok());
        assert!(validate_topic_component("mqtt.topic_prefix", "gamestation", true).is_ok());
    }
}
