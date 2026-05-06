use crate::config::{MqttConfig, RunnersConfig};
use crate::effects::ActionEffects;
use crate::game_process::GameProcessManager;
use crate::mqtt_state::SharedLauncherState;
use crate::types::{Game, LauncherStatus, LockChangedPayload, OnlyGameChangedPayload};
use rumqttc::{Client, Event, LastWill, MqttOptions, Packet, QoS};
use serde::Serialize;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::Emitter;

const AVAILABILITY_ONLINE: &str = "online";
const AVAILABILITY_OFFLINE: &str = "offline";

/// Resolved set of MQTT topics for a given machine id and topic prefix.
#[derive(Clone)]
struct Topics {
    state: String,
    state_prefix: String,
    availability: String,
    action: String,
    cmd_prefix: String,
    cmd_wildcard: String,
    locked_set: String,
    cmd_result: String,
}

impl Topics {
    fn new(prefix: &str, machine_id: &str) -> Self {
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

#[derive(Serialize, Clone)]
struct MqttStatePayload {
    state: String,
    game: Option<String>,
    last_input: String,
    locked: bool,
    only_game: Option<String>,
    /// True when the idle screensaver / game slideshow is currently on screen.
    /// Implies `state == "idle"` (no game running, no menu, etc.).
    slideshow: bool,
    /// True when the in-game "still there?" auto-close prompt is visible.
    /// Implies a game is running (`state == "overlay"`) and the launcher is
    /// in the foreground waiting for the user to confirm or be auto-closed.
    in_game_idle_prompt_active: bool,
}

/// Lock helper that recovers from a poisoned mutex instead of panicking.
fn lock_or_recover<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| {
        log::warn!("MQTT: recovered from poisoned mutex");
        e.into_inner()
    })
}

fn build_state_payload(shared: &SharedLauncherState) -> MqttStatePayload {
    let status = lock_or_recover(&shared.launcher_status).clone();
    let game = lock_or_recover(&shared.current_game_id).clone();
    let last_input = lock_or_recover(&shared.last_input).to_rfc3339();
    let locked = *lock_or_recover(&shared.locked);
    let only_game = lock_or_recover(&shared.only_game_id).clone();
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
        slideshow,
        in_game_idle_prompt_active,
    }
}

fn parse_qos(q: u8) -> QoS {
    match q {
        0 => QoS::AtMostOnce,
        2 => QoS::ExactlyOnce,
        _ => QoS::AtLeastOnce,
    }
}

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
fn dispatch_action(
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
fn handle_message(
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

/// Build the full set of HA-Discovery config payloads for our launcher device.
/// Returns `(topic, payload)` pairs ready to be published as retained messages.
fn build_discovery_messages(
    cfg: &MqttConfig,
    machine_id: &str,
    topics: &Topics,
    games: &[Game],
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
    if !games.is_empty() {
        let mut o = serde_json::Map::new();
        o.insert("name".into(), json!("Launch game"));
        o.insert(
            "command_topic".into(),
            json!(format!("{}launch_game", topics.cmd_prefix)),
        );
        o.insert(
            "options".into(),
            Value::Array(games.iter().map(|g| json!(g.id)).collect()),
        );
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
    }

    out
}

/// Publish the JSON state, individual leaf topics, and (idempotent) availability.
fn publish_state(
    client: &Client,
    topics: &Topics,
    qos: QoS,
    payload: &MqttStatePayload,
) -> Result<(), rumqttc::ClientError> {
    let json = serde_json::to_string(payload).unwrap_or_else(|_| "{}".to_string());
    client.publish(&topics.state, qos, true, json)?;

    // Individual leaves — useful for naive subscribers that don't parse JSON.
    let leaves: [(String, String); 7] = [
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

#[allow(clippy::too_many_arguments)]
pub fn spawn_mqtt_thread(
    config: MqttConfig,
    shared: Arc<SharedLauncherState>,
    app_handle: tauri::AppHandle,
    games: Vec<Game>,
    game_process: Arc<GameProcessManager>,
    publish_rx: std::sync::mpsc::Receiver<()>,
    runners: Arc<RunnersConfig>,
    effects: Arc<dyn ActionEffects>,
) {
    std::thread::spawn(move || {
        // Resolve machine ID (config value, else system hostname).
        let machine_id = config
            .machine_id
            .clone()
            .unwrap_or_else(|| gethostname::gethostname().to_string_lossy().into_owned());
        let machine_id = if machine_id.trim().is_empty() {
            "unknown".to_string()
        } else {
            machine_id
        };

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
                log::warn!("MQTT: username set without password — credentials will not be sent")
            }
            (None, Some(_)) => {
                log::warn!("MQTT: password set without username — credentials will not be sent")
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

        let (client, mut connection) = Client::new(mqttoptions, 32);
        let publisher = client.clone();

        // Network/action thread: drives the event loop and handles incoming messages.
        let cfg_net = config.clone();
        let shared_net = Arc::clone(&shared);
        let app_handle_net = app_handle.clone();
        let games_net = games.clone();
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

                        // 1. Subscribe to all command topics.
                        for topic in [
                            topics_net.action.as_str(),
                            topics_net.cmd_wildcard.as_str(),
                            topics_net.locked_set.as_str(),
                        ] {
                            if let Err(e) = client_net.subscribe(topic, qos) {
                                log::warn!("MQTT subscribe '{}' failed: {}", topic, e);
                            }
                        }

                        // 2. Publish HA discovery (retained) before availability so HA sees
                        //    the entities immediately.
                        if cfg_net.discovery {
                            for (topic, payload) in build_discovery_messages(
                                &cfg_net,
                                &machine_id_net,
                                &topics_net,
                                &games_net,
                            ) {
                                if let Err(e) =
                                    client_net.publish(topic, QoS::AtLeastOnce, true, payload)
                                {
                                    log::warn!("MQTT discovery publish failed: {}", e);
                                }
                            }
                        }

                        // 3. Mark ourselves online.
                        if let Err(e) = client_net.publish(
                            topics_net.availability.as_str(),
                            QoS::AtLeastOnce,
                            true,
                            AVAILABILITY_ONLINE,
                        ) {
                            log::warn!("MQTT availability publish failed: {}", e);
                        }

                        // 4. Initial state snapshot.
                        let payload = build_state_payload(&shared_net);
                        if let Err(e) = publish_state(&client_net, &topics_net, qos, &payload) {
                            log::warn!("MQTT initial state publish failed: {}", e);
                        }
                    }
                    Ok(Event::Incoming(Packet::Publish(p))) => {
                        handle_message(
                            &p.topic,
                            &p.payload,
                            &shared_net,
                            &app_handle_net,
                            &games_net,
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
                        if consecutive_errors == 1 || consecutive_errors.is_power_of_two() {
                            log::warn!(
                                "MQTT connection error ({}x): {} — retrying in {}s",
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
            // Block waiting for the first signal; exit when senders are gone.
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
            if let Err(e) = publish_state(&publisher, &topics, qos, &payload) {
                log::warn!("MQTT publish error: {}", e);
            } else {
                last_payload_json = Some(json);
            }
        }
    });
}
