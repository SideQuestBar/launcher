use crate::config::{MqttConfig, RunnersConfig};
use crate::game_process::GameProcessManager;
use crate::mqtt_state::SharedLauncherState;
use crate::types::{Game, LauncherStatus, LockChangedPayload, OnlyGameChangedPayload};
use rumqttc::{Client, Event, MqttOptions, Packet, QoS};
use serde::Serialize;
use serde_json::Value;
use std::sync::Arc;
use tauri::Emitter;

#[derive(Serialize)]
struct MqttStatePayload {
    state: String,
    game: Option<String>,
    #[serde(rename = "lastInput")]
    last_input: String,
    locked: bool,
    #[serde(rename = "onlyGame")]
    only_game: Option<String>,
}

fn build_state_payload(shared: &SharedLauncherState) -> MqttStatePayload {
    let status = shared.launcher_status.lock().unwrap().clone();
    let game = shared.current_game_id.lock().unwrap().clone();
    let last_input = shared.last_input.lock().unwrap().to_rfc3339();
    let locked = *shared.locked.lock().unwrap();
    let only_game = shared.only_game_id.lock().unwrap().clone();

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
    }
}

fn handle_action(
    payload: &[u8],
    shared: &Arc<SharedLauncherState>,
    app_handle: &tauri::AppHandle,
    games: &[Game],
    game_process: &Arc<GameProcessManager>,
    runners: &Arc<RunnersConfig>,
) {
    let value: Value = match serde_json::from_slice(payload) {
        Ok(v) => v,
        Err(e) => {
            log::warn!("MQTT action parse error: {}", e);
            return;
        }
    };

    let action = value.get("action").and_then(|v| v.as_str()).unwrap_or("");
    log::info!("MQTT action received: {}", action);

    match action {
        "restart" => {
            log::info!("MQTT: launcher restart requested");
            app_handle.restart();
        }
        "reboot" => {
            log::info!("MQTT: system reboot requested");
            let _ = std::process::Command::new("systemctl")
                .arg("reboot")
                .spawn();
        }
        "shutdown" => {
            log::info!("MQTT: system shutdown requested");
            let _ = std::process::Command::new("systemctl")
                .arg("poweroff")
                .spawn();
        }
        "lock" => {
            let new_locked = {
                let mut lock = shared.locked.lock().unwrap();
                *lock = !*lock;
                *lock
            };
            log::info!("MQTT: lock toggled to {}", new_locked);
            shared.trigger_publish();
            let _ = app_handle.emit("lock_changed", LockChangedPayload { locked: new_locked });
        }
        "close_game" => {
            log::info!("MQTT: close_game requested");
            shared.set_status(LauncherStatus::Exiting);
            if let Err(e) = game_process.stop() {
                log::warn!("MQTT close_game failed: {}", e);
            }
        }
        "launch_game" => {
            let game_id = match value.get("gameId").and_then(|v| v.as_str()) {
                Some(id) => id,
                None => {
                    log::warn!("MQTT launch_game: missing gameId");
                    return;
                }
            };
            match games.iter().find(|g| g.id == game_id) {
                Some(game) => {
                    log::info!("MQTT: launching game '{}'", game_id);
                    shared.set_status(LauncherStatus::Launching);
                    if let Err(e) = game_process.launch(
                        &game.launcher,
                        game_id,
                        app_handle.clone(),
                        Arc::clone(shared),
                        runners,
                    ) {
                        log::warn!("MQTT launch_game failed: {}", e);
                    }
                }
                None => log::warn!("MQTT launch_game: game '{}' not found", game_id),
            }
        }
        "only_game" => {
            let requested_id = value
                .get("gameId")
                .and_then(|v| v.as_str())
                .map(String::from);
            let new_only = {
                let mut og = shared.only_game_id.lock().unwrap();
                let new_val = match (&*og, &requested_id) {
                    // Same game already set → toggle off
                    (Some(current), Some(requested)) if current == requested => None,
                    _ => requested_id.clone(),
                };
                *og = new_val.clone();
                new_val
            };
            log::info!("MQTT: only_game set to {:?}", new_only);
            shared.trigger_publish();
            let _ = app_handle.emit(
                "only_game_changed",
                OnlyGameChangedPayload {
                    only_game_id: new_only,
                },
            );
        }
        _ => {
            log::warn!("MQTT: unknown action '{}'", action);
        }
    }
}

pub fn spawn_mqtt_thread(
    config: MqttConfig,
    shared: Arc<SharedLauncherState>,
    app_handle: tauri::AppHandle,
    games: Vec<Game>,
    game_process: Arc<GameProcessManager>,
    publish_rx: std::sync::mpsc::Receiver<()>,
    runners: Arc<RunnersConfig>,
) {
    std::thread::spawn(move || {
        // Resolve machine ID: config value or hostname
        let machine_id = config.machine_id.clone().unwrap_or_else(|| {
            std::process::Command::new("hostname")
                .output()
                .ok()
                .and_then(|o| String::from_utf8(o.stdout).ok())
                .map(|s| s.trim().to_string())
                .unwrap_or_else(|| "unknown".to_string())
        });

        let state_topic = format!("gamestation/{}/state", machine_id);
        let action_topic = format!("gamestation/{}/action", machine_id);

        log::info!(
            "MQTT: machine_id='{}', broker={}:{}",
            machine_id,
            config.host,
            config.port
        );

        let client_id = format!("sidequest-{}", machine_id);
        let mut mqttoptions = MqttOptions::new(&client_id, &config.host, config.port);
        mqttoptions.set_keep_alive(std::time::Duration::from_secs(30));

        if let (Some(u), Some(p)) = (&config.username, &config.password) {
            mqttoptions.set_credentials(u, p);
        }

        let (client, mut connection) = Client::new(mqttoptions, 10);
        let publisher = client.clone();

        // Network/action thread: drives the MQTT event loop and handles incoming messages
        let shared_net = Arc::clone(&shared);
        let app_handle_net = app_handle.clone();
        let games_net = games.clone();
        let game_process_net = Arc::clone(&game_process);
        let runners_net = Arc::clone(&runners);
        let action_topic_net = action_topic.clone();
        let state_topic_net = state_topic.clone();

        std::thread::spawn(move || {
            for notification in connection.iter() {
                match notification {
                    Ok(Event::Incoming(Packet::ConnAck(_))) => {
                        log::info!("MQTT connected to broker");
                        if let Err(e) = client.subscribe(&action_topic_net, QoS::AtLeastOnce) {
                            log::warn!("MQTT subscribe failed: {}", e);
                        }
                        // Publish initial state on connect
                        let payload = build_state_payload(&shared_net);
                        if let Ok(json) = serde_json::to_string(&payload) {
                            let _ = client.publish(&state_topic_net, QoS::AtLeastOnce, true, json);
                        }
                    }
                    Ok(Event::Incoming(Packet::Publish(p))) => {
                        if p.topic == action_topic_net {
                            handle_action(
                                &p.payload,
                                &shared_net,
                                &app_handle_net,
                                &games_net,
                                &game_process_net,
                                &runners_net,
                            );
                        }
                    }
                    Err(e) => {
                        log::warn!("MQTT connection error: {}", e);
                        std::thread::sleep(std::time::Duration::from_secs(5));
                    }
                    _ => {}
                }
            }
        });

        // Publish loop: wakes on trigger_publish() signals and publishes the current state
        for _ in publish_rx.iter() {
            let payload = build_state_payload(&shared);
            match serde_json::to_string(&payload) {
                Ok(json) => {
                    if let Err(e) = publisher.publish(&state_topic, QoS::AtLeastOnce, true, json) {
                        log::warn!("MQTT publish error: {}", e);
                    }
                }
                Err(e) => log::error!("MQTT: failed to serialize state: {}", e),
            }
        }
    });
}
