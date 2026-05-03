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
    /// Combined-action ingress (legacy). JSON `{action,gameId}` payloads.
    pub action: String,
    /// Per-command topic prefix; the verb is appended (`cmd/launch_game`, …).
    pub cmd_prefix: String,
    /// Wildcard subscription that captures every per-command topic.
    pub cmd_wildcard: String,
    /// HA-style switch ingress for the lock state.
    pub locked_set: String,
    /// Non-retained acknowledgement topic for command results.
    pub cmd_result: String,
}

impl Topics {
    pub(super) fn new(prefix: &str, machine_id: &str) -> Self {
        let base = format!("{}/{}", prefix, machine_id);
        Self {
            state: format!("{}/state", base),
            state_prefix: format!("{}/state/", base),
            availability: format!("{}/availability", base),
            action: format!("{}/action", base),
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
        assert_eq!(t.action, "gamestation/cab-01/action");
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
}
