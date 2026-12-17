// SPDX-License-Identifier: GPL-3.0-or-later
//! MQTT client thread, reconnect/backoff loop, and the public
//! [`spawn_mqtt_thread`] entry point.
//!
//! Submodules carve up the rest:
//! - [`topics`] - the resolved set of topic strings.
//! - [`state`] - the published payload, snapshot helper, leaf-publish helper.
//! - [`actions`] - inbound message routing and the action verb dispatch.
//! - [`discovery`] - Home Assistant MQTT-Discovery configs.
//!
//! The [`parse_qos`] helper and the two `AVAILABILITY_*` constants live here
//! because every submodule needs them; `lock_or_recover` is re-exported from
//! [`crate::util`].

mod actions;
mod discovery;
mod state;
mod topics;

use crate::config::{MqttConfig, RunnersConfig};
use crate::effects::ActionEffects;
use crate::game_process::GameProcessManager;
use crate::library::LibraryStore;
use crate::mqtt_state::SharedLauncherState;
use rumqttc::{Client, Event, LastWill, MqttOptions, Packet, QoS, TlsConfiguration, Transport};
use std::sync::Arc;
use std::time::Duration;

pub(crate) use actions::close_game_with_status;
use actions::handle_message;
use discovery::build_discovery_messages;
use state::{build_state_payload, publish_state};
use topics::Topics;

const AVAILABILITY_ONLINE: &str = "online";
const AVAILABILITY_OFFLINE: &str = "offline";

pub(super) use crate::util::lock_or_recover;

/// Map a `0`/`1`/`2` config value to a [`rumqttc::QoS`]. Any other input
/// falls back to `AtLeastOnce` (QoS 1), which is also the documented default.
fn parse_qos(q: u8) -> QoS {
    match q {
        0 => QoS::AtMostOnce,
        2 => QoS::ExactlyOnce,
        _ => QoS::AtLeastOnce,
    }
}

/// `mqtt.machine_id`, or the hostname when unset/blank, or `unknown` when the
/// hostname is empty too. The single source of the machine id: topics and the
/// remote-management status report both go through here.
pub(crate) fn resolve_machine_id(config: &MqttConfig) -> String {
    if let Some(id) = config.machine_id.clone().filter(|id| !id.trim().is_empty()) {
        return id;
    }
    let hostname = gethostname::gethostname().to_string_lossy().into_owned();
    if hostname.trim().is_empty() {
        "unknown".to_string()
    } else {
        hostname
    }
}

/// The `(topicPrefix, machineId)` the MQTT thread will use, or `None` when it
/// would refuse to start because either is not a valid topic component.
pub(crate) fn status_identity(config: &MqttConfig) -> Option<crate::remote::MqttIdentity> {
    let machine_id = resolve_machine_id(config);
    let valid = topics::validate_topic_component("mqtt.topic_prefix", &config.topic_prefix, true)
        .is_ok()
        && topics::validate_topic_component("machine_id", &machine_id, false).is_ok();
    valid.then(|| crate::remote::MqttIdentity {
        topic_prefix: config.topic_prefix.clone(),
        machine_id,
    })
}

#[allow(clippy::too_many_arguments)]
pub fn spawn_mqtt_thread(
    mut config: MqttConfig,
    shared: Arc<SharedLauncherState>,
    app_handle: tauri::AppHandle,
    library: Arc<LibraryStore>,
    game_process: Arc<GameProcessManager>,
    publish_rx: std::sync::mpsc::Receiver<()>,
    runners: Arc<RunnersConfig>,
    effects: Arc<dyn ActionEffects>,
    remote_enabled: bool,
) {
    std::thread::spawn(move || {
        let machine_id = resolve_machine_id(&config);
        if config
            .machine_id
            .as_deref()
            .is_none_or(|id| id.trim().is_empty())
        {
            if machine_id == "unknown" {
                log::warn!(
                    "MQTT: mqtt.machine_id is unset and the hostname is empty - using \
                     'unknown'. EVERY host in this state shares the same topics; set \
                     mqtt.machine_id explicitly."
                );
            } else {
                log::warn!(
                    "MQTT: mqtt.machine_id is unset - falling back to the hostname \
                     '{machine_id}'. Set it explicitly so topics survive a hostname change \
                     and cannot collide with another cabinet."
                );
            }
        }

        // Fail loudly rather than build subscriptions that can never match:
        // a wildcard or separator here silently breaks every command topic.
        for (label, value, allow_slash) in [
            ("mqtt.topic_prefix", config.topic_prefix.as_str(), true),
            ("machine_id", machine_id.as_str(), false),
        ] {
            if let Err(e) = topics::validate_topic_component(label, value, allow_slash) {
                log::error!("MQTT: {e} - MQTT disabled");
                return;
            }
        }

        // A bad discovery_prefix only breaks Home Assistant discovery, so it
        // degrades to discovery-off rather than taking the whole integration
        // down with it - commands and state still work.
        if config.discovery {
            if let Err(e) = topics::validate_topic_component(
                "mqtt.discovery_prefix",
                &config.discovery_prefix,
                true,
            ) {
                log::error!("MQTT: {e} - Home Assistant discovery disabled");
                config.discovery = false;
            }
        }

        let topics = Topics::new(&config.topic_prefix, &machine_id);
        let topics_net = topics.clone();
        let qos = parse_qos(config.qos);

        log::info!(
            "MQTT: machine_id='{}', broker={}:{}, prefix='{}', qos={}, discovery={}",
            machine_id,
            config.host,
            config.port,
            config.topic_prefix,
            config.qos,
            config.discovery
        );

        // Warn on half-configured credentials so users notice silent drops.
        match (&config.username, &config.password) {
            (Some(_), None) => {
                log::warn!("MQTT: username set without password - credentials will not be sent")
            }
            (None, Some(_)) => {
                log::warn!("MQTT: password set without username - credentials will not be sent")
            }
            _ => {}
        }

        let client_id = format!("sidelauncher-{}", machine_id);
        let mut mqttoptions = MqttOptions::new(&client_id, &config.host, config.port);
        mqttoptions.set_keep_alive(Duration::from_secs(30));
        // LWT: broker auto-publishes "offline" if our connection drops without a clean disconnect.
        mqttoptions.set_last_will(LastWill::new(
            topics.availability.clone(),
            AVAILABILITY_OFFLINE,
            QoS::AtLeastOnce,
            true,
        ));
        if let (Some(u), Some(p)) = (&config.username, &config.password) {
            mqttoptions.set_credentials(u, p);
        }

        if let Some(tls) = config.tls.as_ref().filter(|t| t.enabled) {
            // Fail closed: a TLS request without a verifiable CA must not
            // silently degrade to plain TCP (the whole point is to keep
            // credentials and shutdown commands off the wire in cleartext).
            let Some(ca_path) = &tls.ca_cert else {
                log::error!("MQTT: tls.enabled is set but tls.ca_cert is missing - MQTT disabled");
                return;
            };
            let ca_path = crate::config::expand_tilde(ca_path);
            let ca = match std::fs::read(&ca_path) {
                Ok(bytes) => bytes,
                Err(e) => {
                    log::error!(
                        "MQTT: failed to read tls.ca_cert '{ca_path}': {e} - MQTT disabled"
                    );
                    return;
                }
            };
            mqttoptions.set_transport(Transport::Tls(TlsConfiguration::Simple {
                ca,
                alpn: None,
                client_auth: None,
            }));
            log::info!("MQTT: TLS enabled (CA: {ca_path})");
        }

        // Cap on the bounded request channel between `Client::publish()` /
        // `Client::subscribe()` and the eventloop. The sync Client BLOCKS
        // when this channel is full, and the eventloop only drains it
        // between calls to `connection.iter().next()` - i.e. **not while
        // we're inside a match arm in the loop body below**.
        //
        // On ConnAck we issue a burst of ~3 subscribes + N discovery
        // publishes + 1 availability + 10 state publishes (1 JSON + 9
        // leaves), all back-to-back, before yielding back to `iter()`. With
        // HA discovery enabled and a typical config this is ~33 requests;
        // a few more games or categories pushes it past 32 and the inner
        // thread wedges. Keeping the cap generously above the realistic
        // worst case is the simplest fix; a queue of a few hundred
        // pointers costs nothing.
        const REQUEST_CHANNEL_CAP: usize = 256;
        let (client, mut connection) = Client::new(mqttoptions, REQUEST_CHANNEL_CAP);
        let publisher = client.clone();

        // The library reloaded: Home Assistant's game and category selects
        // follow. Never blocks the reloading thread: while the broker is
        // away the messages are dropped, and the next ConnAck publishes them.
        if config.discovery {
            let (cfg, machine_id, topics, client) = (
                config.clone(),
                machine_id.clone(),
                topics.clone(),
                client.clone(),
            );
            library.on_change(move |now| {
                for (topic, payload) in build_discovery_messages(
                    &cfg,
                    &machine_id,
                    &topics,
                    &now.listed_games(),
                    &now.categories,
                    remote_enabled,
                ) {
                    if let Err(e) = client.try_publish(topic, QoS::AtLeastOnce, true, payload) {
                        log::warn!("MQTT discovery update not sent: {e}");
                        break;
                    }
                }
            });
        }

        // Network/action thread: drives the event loop and handles incoming messages.
        let cfg_net = config.clone();
        let shared_net = Arc::clone(&shared);
        let app_handle_net = app_handle.clone();
        let library_net = Arc::clone(&library);
        let game_process_net = Arc::clone(&game_process);
        let runners_net = Arc::clone(&runners);
        let machine_id_net = machine_id.clone();
        let client_net = client.clone();
        let effects_net = Arc::clone(&effects);

        std::thread::spawn(move || {
            let mut consecutive_errors: u32 = 0;
            for notification in connection.iter() {
                match notification {
                    Ok(Event::Incoming(Packet::ConnAck(_))) => {
                        log::info!("MQTT connected to broker");
                        consecutive_errors = 0;

                        for topic in [
                            topics_net.cmd_wildcard.as_str(),
                            topics_net.locked_set.as_str(),
                        ] {
                            if let Err(e) = client_net.subscribe(topic, qos) {
                                log::warn!("MQTT subscribe '{}' failed: {}", topic, e);
                            }
                        }

                        // HA discovery is published BEFORE availability so
                        // Home Assistant has the entity definitions in hand
                        // by the time the online state lands.
                        if cfg_net.discovery {
                            // Previews are only for the players the platform
                            // names: MQTT (Home Assistant, the platform's
                            // remote control) never sees them.
                            let library = library_net.snapshot();
                            for (topic, payload) in build_discovery_messages(
                                &cfg_net,
                                &machine_id_net,
                                &topics_net,
                                &library.listed_games(),
                                &library.categories,
                                remote_enabled,
                            ) {
                                if let Err(e) =
                                    client_net.publish(topic, QoS::AtLeastOnce, true, payload)
                                {
                                    log::warn!("MQTT discovery publish failed: {}", e);
                                }
                            }
                        }

                        if let Err(e) = client_net.publish(
                            topics_net.availability.as_str(),
                            QoS::AtLeastOnce,
                            true,
                            AVAILABILITY_ONLINE,
                        ) {
                            log::warn!("MQTT availability publish failed: {}", e);
                        }

                        let payload = build_state_payload(&shared_net);
                        publish_state(&client_net, &topics_net, qos, &payload);
                    }
                    Ok(Event::Incoming(Packet::Publish(p))) => {
                        let library = library_net.snapshot();
                        handle_message(
                            &p.topic,
                            &p.payload,
                            p.retain,
                            &shared_net,
                            &app_handle_net,
                            &library.listed_games(),
                            &library.categories,
                            &game_process_net,
                            &runners_net,
                            &cfg_net,
                            &client_net,
                            &topics_net,
                            effects_net.as_ref(),
                        );
                    }
                    Err(e) => {
                        consecutive_errors = consecutive_errors.saturating_add(1);
                        // Exponential backoff capped at 60s. The blocking eventloop already
                        // retries internally, so sleeping here just throttles error spam.
                        let delay_secs = std::cmp::min(60u64, 1u64 << consecutive_errors.min(6));
                        if consecutive_errors.is_power_of_two() {
                            log::warn!(
                                "MQTT connection error ({}x): {} - retrying in {}s",
                                consecutive_errors,
                                e,
                                delay_secs
                            );
                        }
                        std::thread::sleep(Duration::from_secs(delay_secs));
                    }
                    _ => {}
                }
            }
        });

        // Publish loop: wakes on trigger_publish() signals, drains the channel
        // so a burst collapses to one publish, and skips republishing the same
        // payload back-to-back.
        let mut last_payload_json: Option<String> = None;
        loop {
            if publish_rx.recv().is_err() {
                break;
            }
            // Drain any backlog so a burst becomes a single publish.
            while publish_rx.try_recv().is_ok() {}

            let payload = build_state_payload(&shared);
            let json = match serde_json::to_string(&payload) {
                Ok(s) => s,
                Err(e) => {
                    log::error!("MQTT: failed to serialise state: {}", e);
                    continue;
                }
            };
            if last_payload_json.as_deref() == Some(json.as_str()) {
                continue;
            }
            if publish_state(&publisher, &topics, qos, &payload) {
                last_payload_json = Some(json);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(machine_id: Option<&str>, prefix: &str) -> MqttConfig {
        MqttConfig {
            host: "broker".into(),
            port: 1883,
            username: None,
            password: None,
            machine_id: machine_id.map(String::from),
            topic_prefix: prefix.into(),
            qos: 1,
            discovery: false,
            discovery_prefix: "homeassistant".into(),
            allow_system_actions: false,
            tls: None,
        }
    }

    #[test]
    fn machine_id_prefers_config_and_falls_back_to_hostname() {
        assert_eq!(resolve_machine_id(&cfg(Some("cab-01"), "gs")), "cab-01");
        let host = gethostname::gethostname().to_string_lossy().into_owned();
        let expected = if host.trim().is_empty() {
            "unknown".to_string()
        } else {
            host
        };
        assert_eq!(resolve_machine_id(&cfg(None, "gs")), expected);
        assert_eq!(resolve_machine_id(&cfg(Some("  "), "gs")), expected);
    }

    #[test]
    fn status_identity_mirrors_what_the_mqtt_thread_would_use() {
        let id = status_identity(&cfg(Some("cab-01"), "gamestation")).unwrap();
        assert_eq!(id.topic_prefix, "gamestation");
        assert_eq!(id.machine_id, "cab-01");
        // The MQTT thread refuses these, so there is no identity to report.
        assert!(status_identity(&cfg(Some("cab/01"), "gamestation")).is_none());
        assert!(status_identity(&cfg(Some("cab-01"), "game#")).is_none());
    }
}
