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
use rumqttc::{
    Client, Connection, Event, LastWill, MqttOptions, Packet, Publish, QoS, TlsConfiguration,
    Transport,
};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use actions::handle_message;
pub(crate) use actions::{close_game, close_game_with_status};
use discovery::build_discovery_messages;
use state::{build_state_payload, publish_state};
use topics::Topics;

const AVAILABILITY_ONLINE: &str = "online";
const AVAILABILITY_OFFLINE: &str = "offline";

/// Room between `Client` and rumqttc's event loop, far more than the ~35
/// messages of [`Broker::connected`]: the thread that queues them is the one
/// that empties the queue afterwards.
const REQUEST_CHANNEL_CAP: usize = 256;

/// Largest packet in either direction. rumqttc's 10 KiB are too little for
/// Home Assistant's select with a few hundred games, and an exceeded limit
/// ends the connection: a large message retained on a command topic would do
/// so after every reconnect.
const MAX_PACKET_SIZE: usize = 256 * 1024;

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

        let mut mqttoptions = mqtt_options(&config, &machine_id, &topics);
        if let Some(tls) = config.tls.as_ref().filter(|t| t.enabled) {
            // Fail closed: a TLS request without a verifiable CA must not
            // silently degrade to plain TCP (the whole point is to keep
            // credentials and shutdown commands off the wire in cleartext).
            match tls_configuration(tls.ca_cert.as_deref()) {
                Ok(tls) => mqttoptions.set_transport(Transport::Tls(tls)),
                Err(e) => {
                    log::error!("MQTT: {e} - MQTT disabled");
                    return;
                }
            };
        }

        let (client, connection) = Client::new(mqttoptions, REQUEST_CHANNEL_CAP);
        let broker = Broker {
            client,
            topics,
            qos,
            session: Arc::default(),
        };

        // The library reloaded: Home Assistant's game and category selects
        // follow.
        if config.discovery {
            let (cfg, machine_id, broker) = (config.clone(), machine_id.clone(), broker.clone());
            library.on_change(move |now| {
                broker.publish_discovery(|| {
                    build_discovery_messages(
                        &cfg,
                        &machine_id,
                        &broker.topics,
                        &now.listed_games(),
                        &now.categories,
                        remote_enabled,
                    )
                });
            });
        }

        // Network/action thread: drives the event loop and handles incoming messages.
        let broker_net = broker.clone();
        let shared_net = Arc::clone(&shared);
        std::thread::spawn(move || {
            let discovery = || {
                if !config.discovery {
                    return Vec::new();
                }
                // Previews are only for the players the platform names: MQTT
                // (Home Assistant, the platform's remote control) never sees
                // them.
                let library = library.snapshot();
                build_discovery_messages(
                    &config,
                    &machine_id,
                    &broker_net.topics,
                    &library.listed_games(),
                    &library.categories,
                    remote_enabled,
                )
            };
            let on_message = |p: &Publish| {
                let library = library.snapshot();
                handle_message(
                    &p.topic,
                    &p.payload,
                    p.retain,
                    &shared_net,
                    &app_handle,
                    &library.listed_games(),
                    &library.categories,
                    &game_process,
                    &runners,
                    &config,
                    &broker_net.client,
                    &broker_net.topics,
                    effects.as_ref(),
                );
            };
            run_connection(
                connection,
                &broker_net,
                &shared_net,
                retry_delay,
                discovery,
                on_message,
            );
        });

        publish_changes(&broker, &shared, &publish_rx);
    });
}

/// Everything about the connection but TLS.
fn mqtt_options(config: &MqttConfig, machine_id: &str, topics: &Topics) -> MqttOptions {
    let client_id = format!("sidelauncher-{}", machine_id);
    let mut options = MqttOptions::new(&client_id, &config.host, config.port);
    options.set_keep_alive(Duration::from_secs(30));
    options.set_max_packet_size(MAX_PACKET_SIZE, MAX_PACKET_SIZE);
    // LWT: broker auto-publishes "offline" if our connection drops without a clean disconnect.
    options.set_last_will(LastWill::new(
        topics.availability.clone(),
        AVAILABILITY_OFFLINE,
        QoS::AtLeastOnce,
        true,
    ));
    if let (Some(u), Some(p)) = (&config.username, &config.password) {
        options.set_credentials(u, p);
    }
    options
}

/// How the broker is verified: with the CA in `ca_cert`, or with those the
/// system trusts.
fn tls_configuration(ca_cert: Option<&str>) -> Result<TlsConfiguration, String> {
    let Some(ca_path) = ca_cert.filter(|p| !p.trim().is_empty()) else {
        return system_tls(rustls_native_certs::load_native_certs());
    };
    let ca_path = crate::config::expand_tilde(ca_path);
    let ca = std::fs::read(&ca_path)
        .map_err(|e| format!("failed to read tls.ca_cert '{ca_path}': {e}"))?;
    log::info!("MQTT: TLS enabled (CA: {ca_path})");
    Ok(TlsConfiguration::Simple {
        ca,
        alpn: None,
        client_auth: None,
    })
}

/// Trusts the certificates `found` on the system. rumqttc's own default does
/// that too, but panics over a single one it can't read.
fn system_tls(found: rustls_native_certs::CertificateResult) -> Result<TlsConfiguration, String> {
    for e in &found.errors {
        log::warn!("MQTT: skipped some of the system's CA certificates: {e}");
    }
    let mut roots = rustls::RootCertStore::empty();
    let (trusted, _) = roots.add_parsable_certificates(found.certs);
    if trusted == 0 {
        return Err(
            "tls.enabled is set, but the system has no CA certificates to verify the broker \
             with: install them (the package ca-certificates) or set tls.ca_cert"
                .into(),
        );
    }
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("can't set up TLS: {e}"))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    log::info!("MQTT: TLS enabled (the system's {trusted} CA certificates)");
    Ok(TlsConfiguration::Rustls(Arc::new(config)))
}

/// Exponential backoff capped at 60s.
fn retry_delay(consecutive_errors: u32) -> Duration {
    Duration::from_secs(std::cmp::min(60, 1 << consecutive_errors.min(6)))
}

/// The broker, as the launcher's threads talk to it.
///
/// Nothing is queued while it is away. rumqttc empties its queue only while it
/// is connected, and the thread that does so answers a new connection by
/// queueing the subscriptions: with a queue that filled up meanwhile, it would
/// wait for itself forever. Nothing is lost by that, as every connection
/// starts with the current state.
#[derive(Clone)]
struct Broker {
    client: Client,
    topics: Topics,
    qos: QoS,
    session: Arc<Mutex<Session>>,
}

/// What the broker knows on the current connection.
#[derive(Default)]
struct Session {
    connected: bool,
    /// The state sent last, to skip repeats.
    state_json: Option<String>,
}

impl Broker {
    /// A connection was made: subscribe, and say everything the broker may
    /// have missed.
    fn connected(
        &self,
        shared: &SharedLauncherState,
        discovery: impl FnOnce() -> Vec<(String, String)>,
    ) {
        let mut session = lock_or_recover(&self.session);
        *session = Session {
            connected: true,
            state_json: None,
        };
        for topic in [&self.topics.cmd_wildcard, &self.topics.locked_set] {
            if let Err(e) = self.client.subscribe(topic, self.qos) {
                log::warn!("MQTT subscribe '{topic}' failed: {e}");
            }
        }
        // HA discovery is published BEFORE availability so Home Assistant has
        // the entity definitions in hand by the time the online state lands.
        for (topic, payload) in discovery() {
            if let Err(e) = self.client.publish(topic, QoS::AtLeastOnce, true, payload) {
                log::warn!("MQTT discovery publish failed: {e}");
            }
        }
        if let Err(e) = self.client.publish(
            &self.topics.availability,
            QoS::AtLeastOnce,
            true,
            AVAILABILITY_ONLINE,
        ) {
            log::warn!("MQTT availability publish failed: {e}");
        }
        self.queue_state(&mut session, shared);
    }

    fn disconnected(&self) {
        *lock_or_recover(&self.session) = Session::default();
    }

    /// Publishes the current state, unless the broker already has it.
    fn publish_state(&self, shared: &SharedLauncherState) {
        let mut session = lock_or_recover(&self.session);
        if session.connected {
            self.queue_state(&mut session, shared);
        }
    }

    fn queue_state(&self, session: &mut Session, shared: &SharedLauncherState) {
        let payload = build_state_payload(shared);
        let json = match serde_json::to_string(&payload) {
            Ok(s) => s,
            Err(e) => {
                log::error!("MQTT: failed to serialise state: {}", e);
                return;
            }
        };
        if session.state_json.as_deref() == Some(json.as_str()) {
            return;
        }
        if publish_state(&self.client, &self.topics, self.qos, &payload) {
            session.state_json = Some(json);
        }
    }

    /// Publishes Home Assistant's entities again after they changed.
    fn publish_discovery(&self, messages: impl FnOnce() -> Vec<(String, String)>) {
        let session = lock_or_recover(&self.session);
        if !session.connected {
            return;
        }
        for (topic, payload) in messages() {
            if let Err(e) = self
                .client
                .try_publish(topic, QoS::AtLeastOnce, true, payload)
            {
                log::warn!("MQTT discovery update not sent: {e}");
                break;
            }
        }
    }
}

/// Drives the connection, reconnecting for as long as the launcher runs.
fn run_connection(
    mut connection: Connection,
    broker: &Broker,
    shared: &SharedLauncherState,
    retry_delay: impl Fn(u32) -> Duration,
    discovery: impl Fn() -> Vec<(String, String)>,
    on_message: impl Fn(&Publish),
) {
    let mut consecutive_errors: u32 = 0;
    for notification in connection.iter() {
        match notification {
            Ok(Event::Incoming(Packet::ConnAck(_))) => {
                log::info!("MQTT connected to broker");
                consecutive_errors = 0;
                broker.connected(shared, &discovery);
            }
            Ok(Event::Incoming(Packet::Publish(p))) => on_message(&p),
            Err(e) => {
                broker.disconnected();
                consecutive_errors = consecutive_errors.saturating_add(1);
                // The blocking eventloop already retries internally, so
                // sleeping here just throttles error spam.
                let delay = retry_delay(consecutive_errors);
                if consecutive_errors.is_power_of_two() {
                    log::warn!(
                        "MQTT connection error ({}x): {} - retrying in {}s",
                        consecutive_errors,
                        e,
                        delay.as_secs()
                    );
                }
                std::thread::sleep(delay);
            }
            _ => {}
        }
    }
}

/// Publishes the state on every signal. A burst collapses to one publish.
fn publish_changes(
    broker: &Broker,
    shared: &SharedLauncherState,
    changes: &std::sync::mpsc::Receiver<()>,
) {
    while changes.recv().is_ok() {
        while changes.try_recv().is_ok() {}
        broker.publish_state(shared);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::LauncherStatus;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;
    use std::time::Instant;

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

    /// A CA certificate, valid until 2126.
    const CA: &str = "-----BEGIN CERTIFICATE-----
MIIBWjCCAQCgAwIBAgIUJ6YihlIdXvIqkziVPm+Jbqyp8n0wCgYIKoZIzj0EAwIw
EjEQMA4GA1UEAwwHVGVzdCBDQTAgFw0yNjEyMjMxNzU2MDhaGA8yMTI2MTEyOTE3
NTYwOFowEjEQMA4GA1UEAwwHVGVzdCBDQTBZMBMGByqGSM49AgEGCCqGSM49AwEH
A0IABGo760aOzrJchCNkZ8WU1blqp6J/mbGMdRhqAy0mYOuSPrPW2IQOF+y5P/1K
2/klKGACc7Ejxf3vYX8EP1bz+kKjMjAwMB0GA1UdDgQWBBShF4rA3B+5gr3GJ2zn
Yn4h7kthfTAPBgNVHRMBAf8EBTADAQH/MAoGCCqGSM49BAMCA0gAMEUCIQDF9+jL
xhEIFxwV56732UkBJrvEIo8exRDhGeEnY0HfpQIgaxFRem3+zVNKqR1X8+4eWZMC
otANN/YYktQD6ejQ7ow=
-----END CERTIFICATE-----
";

    #[test]
    fn a_broker_without_its_own_ca_is_verified_with_the_systems() {
        use rustls::pki_types::{pem::PemObject, CertificateDer};
        // What a machine may have next to it must not matter.
        let mut found = rustls_native_certs::CertificateResult::default();
        found.certs.push(CertificateDer::from(b"garbage".to_vec()));
        found
            .certs
            .push(CertificateDer::from_pem_slice(CA.as_bytes()).unwrap());
        assert!(matches!(system_tls(found), Ok(TlsConfiguration::Rustls(_))));

        let none = system_tls(rustls_native_certs::CertificateResult::default());
        let Err(message) = none else {
            panic!("nothing could be verified with no certificate at all");
        };
        assert!(message.contains("tls.ca_cert"), "{message}");

        for unset in [None, Some(""), Some(" ")] {
            match tls_configuration(unset) {
                Ok(tls) => assert!(matches!(tls, TlsConfiguration::Rustls(_))),
                // This machine has no certificates.
                Err(e) => assert_eq!(e, message),
            }
        }
    }

    #[test]
    fn a_ca_certificate_that_is_set_is_the_one_used() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("ca.pem");
        let Err(e) = tls_configuration(path.to_str()) else {
            panic!("a missing file must not fall back to another CA");
        };
        assert!(e.contains(path.to_str().unwrap()), "{e}");
        std::fs::write(&path, CA).unwrap();
        assert!(matches!(
            tls_configuration(path.to_str()),
            Ok(TlsConfiguration::Simple { ca, .. }) if ca == CA.as_bytes()
        ));
    }

    /// A broker on a local port: answers what the client waits for and hands
    /// out every packet it gets.
    struct FakeBroker {
        port: u16,
        /// Connections are accepted and dropped at once.
        away: Arc<AtomicBool>,
        connection: Arc<Mutex<Option<TcpStream>>>,
        packets: mpsc::Receiver<Packet>,
    }

    impl FakeBroker {
        fn start(away: bool) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let away = Arc::new(AtomicBool::new(away));
            let connection = Arc::new(Mutex::new(None));
            let (tx, packets) = mpsc::channel();
            let (is_away, current) = (Arc::clone(&away), Arc::clone(&connection));
            std::thread::spawn(move || {
                for stream in listener.incoming().map(Result::unwrap) {
                    if !is_away.load(Ordering::SeqCst) {
                        *current.lock().unwrap() = Some(stream.try_clone().unwrap());
                        Self::serve(stream, &tx);
                    }
                }
            });
            Self {
                port,
                away,
                connection,
                packets,
            }
        }

        fn serve(mut stream: TcpStream, packets: &mpsc::Sender<Packet>) {
            let mut inbox = Default::default();
            let mut chunk = [0u8; 4096];
            loop {
                let packet = match Packet::read(&mut inbox, 1024 * 1024) {
                    Ok(packet) => packet,
                    Err(rumqttc::mqttbytes::Error::InsufficientBytes(_)) => {
                        match stream.read(&mut chunk) {
                            Ok(0) | Err(_) => return,
                            Ok(n) => inbox.extend_from_slice(&chunk[..n]),
                        }
                        continue;
                    }
                    Err(e) => panic!("not MQTT: {e:?}"),
                };
                let reply = match &packet {
                    Packet::Connect(_) => Some(Packet::ConnAck(rumqttc::ConnAck::new(
                        rumqttc::ConnectReturnCode::Success,
                        false,
                    ))),
                    Packet::Subscribe(s) => Some(Packet::SubAck(rumqttc::SubAck::new(
                        s.pkid,
                        vec![rumqttc::SubscribeReasonCode::Success(QoS::AtLeastOnce)],
                    ))),
                    Packet::Publish(p) => Some(Packet::PubAck(rumqttc::PubAck::new(p.pkid))),
                    Packet::PingReq => Some(Packet::PingResp),
                    _ => None,
                };
                if reply.is_some_and(|r| !Self::write(&mut stream, &r)) {
                    return;
                }
                if packets.send(packet).is_err() {
                    return;
                }
            }
        }

        fn write(stream: &mut TcpStream, packet: &Packet) -> bool {
            let mut bytes = Default::default();
            packet.write(&mut bytes, 1024 * 1024).unwrap();
            stream.write_all(&bytes).is_ok()
        }

        fn go_away(&self) {
            self.away.store(true, Ordering::SeqCst);
            if let Some(stream) = self.connection.lock().unwrap().take() {
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }
        }

        fn come_back(&self) {
            self.away.store(false, Ordering::SeqCst);
        }

        fn send(&self, topic: &str, payload: &[u8]) {
            let publish = Packet::Publish(Publish::new(topic, QoS::AtMostOnce, payload));
            let mut connection = self.connection.lock().unwrap();
            assert!(Self::write(connection.as_mut().unwrap(), &publish));
        }

        /// Reads on until a packet satisfies `wanted`.
        fn wait_for<T>(&self, what: &str, wanted: impl Fn(&Packet) -> Option<T>) -> T {
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                let left = deadline.saturating_duration_since(Instant::now());
                match self.packets.recv_timeout(left) {
                    Ok(packet) => {
                        if let Some(found) = wanted(&packet) {
                            return found;
                        }
                    }
                    Err(_) => panic!("the broker never got {what}"),
                }
            }
        }

        fn wait_for_subscription(&self, topic: &str) {
            self.wait_for(&format!("a subscription to {topic}"), |p| match p {
                Packet::Subscribe(s) if s.filters.iter().any(|f| f.path == topic) => Some(()),
                _ => None,
            });
        }

        /// Until the retained state says `game`.
        fn wait_for_game(&self, game: &str) {
            self.wait_for(&format!("the state with {game}"), |p| match p {
                Packet::Publish(p) if p.topic == "gs/cab-01/state" => {
                    let state: serde_json::Value = serde_json::from_slice(&p.payload).unwrap();
                    (p.retain && state["game"] == game).then_some(())
                }
                _ => None,
            });
        }
    }

    /// The launcher's side of the connection, as [`spawn_mqtt_thread`] sets it
    /// up. Returns the state it publishes and the messages it receives.
    fn connect(
        port: u16,
        discovery: Vec<(String, String)>,
    ) -> (Arc<SharedLauncherState>, mpsc::Receiver<Publish>) {
        let mut config = cfg(Some("cab-01"), "gs");
        config.host = "127.0.0.1".into();
        config.port = port;
        let topics = Topics::new("gs", "cab-01");
        let (client, connection) = Client::new(
            mqtt_options(&config, "cab-01", &topics),
            REQUEST_CHANNEL_CAP,
        );
        let broker = Broker {
            client,
            topics,
            qos: QoS::AtLeastOnce,
            session: Arc::default(),
        };
        let (publish_tx, publish_rx) = mpsc::channel();
        let shared = SharedLauncherState::new(publish_tx);
        let (messages_tx, messages) = mpsc::channel();
        let (broker_net, shared_net) = (broker.clone(), Arc::clone(&shared));
        std::thread::spawn(move || {
            run_connection(
                connection,
                &broker_net,
                &shared_net,
                |_| Duration::from_millis(10),
                || discovery.clone(),
                |p| drop(messages_tx.send(p.clone())),
            )
        });
        let shared_loop = Arc::clone(&shared);
        std::thread::spawn(move || publish_changes(&broker, &shared_loop, &publish_rx));
        (shared, messages)
    }

    #[test]
    fn a_station_comes_back_after_any_time_without_its_broker() {
        let broker = FakeBroker::start(true);
        let (shared, messages) = connect(broker.port, Vec::new());
        let select = |game: &str| {
            shared.set_status_and_game(LauncherStatus::Menu, Some(game.into()));
        };
        // Before the first connection, and after losing one.
        for round in 1..=2 {
            for n in 0..40 {
                select(&format!("game-{round}-{n}"));
                std::thread::sleep(Duration::from_millis(5));
            }
            broker.come_back();
            broker.wait_for_subscription("gs/cab-01/cmd/+");
            broker.wait_for_subscription("gs/cab-01/locked/set");
            broker.wait_for_game(&format!("game-{round}-39"));
            broker.send("gs/cab-01/cmd/close_game", b"");
            let message = messages.recv_timeout(Duration::from_secs(10)).unwrap();
            assert_eq!(message.topic, "gs/cab-01/cmd/close_game");

            // What was sent on this connection isn't what the broker knows
            // on the next one.
            select("celeste");
            broker.wait_for_game("celeste");
            broker.go_away();
        }
        select("hollow-knight");
        std::thread::sleep(Duration::from_millis(50));
        broker.come_back();
        broker.wait_for_game("hollow-knight");
        select("celeste");
        broker.wait_for_game("celeste");
    }

    #[test]
    fn large_packets_pass_in_both_directions() {
        let large = "x".repeat(100 * 1024);
        let broker = FakeBroker::start(false);
        let (_shared, messages) = connect(broker.port, vec![("ha/select".into(), large.clone())]);
        broker.wait_for("the large discovery message", |p| match p {
            Packet::Publish(p) if p.topic == "ha/select" => {
                assert_eq!(p.payload.len(), large.len());
                Some(())
            }
            _ => None,
        });
        broker.send("gs/cab-01/cmd/notify", large.as_bytes());
        let message = messages.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(message.payload.len(), large.len());
    }
}
