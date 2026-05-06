// SPDX-License-Identifier: GPL-3.0-or-later
use crate::mqtt_state::SharedLauncherState;
use crate::types::{ControllerConnectionPayload, ControllerInputPayload, LauncherStatus};
use crate::AppState;
use gilrs::{Axis, Button, EventType, Gilrs, MappingSource};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;
use tauri::{Emitter, Manager};

const REPEAT_INITIAL_DELAY_MS: u128 = 400;
const REPEAT_INTERVAL_MS: u128 = 100;

fn is_repeatable(action: &str) -> bool {
    matches!(
        action,
        "nav_left" | "nav_right" | "nav_up" | "nav_down" | "lb" | "rb"
    )
}

pub fn spawn_controller_thread(
    app_handle: tauri::AppHandle,
    shared: Arc<SharedLauncherState>,
    deadzone: f32,
) {
    // Clamp into a sane range — a deadzone of 1.0 would silence the stick
    // entirely (axis values are in [-1.0, 1.0]); 0.0 means "no deadzone"
    // which is fine in principle but rarely what a user wants to type.
    let deadzone = deadzone.clamp(0.0, 0.99);
    log::info!("Controller stick deadzone: ±{:.2}", deadzone);
    std::thread::spawn(move || {
        let mut gilrs = match Gilrs::new() {
            Ok(g) => g,
            Err(e) => {
                log::error!("Failed to initialize gilrs: {}", e);
                return;
            }
        };

        // Seed the initial count from already-connected gamepads so the backend
        // count is correct before the frontend registers its event listeners.
        // Filter to SdlMappings / Driver — keyboards and mice show as None.
        let mut connected_ids: HashSet<usize> = gilrs
            .gamepads()
            .inspect(|(id, gp)| {
                let n: usize = (*id).into();
                log::info!(
                    "gilrs device at startup: id={} name={:?} os_name={:?} mapping={:?}",
                    n,
                    gp.name(),
                    gp.os_name(),
                    gp.mapping_source()
                );
            })
            .filter(|(_, gp)| gp.mapping_source() == MappingSource::SdlMappings)
            .map(|(id, _)| id.into())
            .collect();
        log::info!(
            "Initial gamepad count after filter: {}",
            connected_ids.len()
        );
        if let Some(state) = app_handle.try_state::<AppState>() {
            if let Ok(mut count) = state.controller_count.lock() {
                *count = connected_ids.len();
            }
        }

        // Track axis state per (gamepad, axis) to debounce direction changes
        let mut axis_triggered: HashMap<(usize, &'static str), Option<String>> = HashMap::new();

        // (gamepad_id, action) -> (first_pressed, last_emitted) for auto-repeat
        let mut held_actions: HashMap<(usize, String), (Instant, Instant)> = HashMap::new();

        loop {
            let now = Instant::now();

            while let Some(event) = gilrs.next_event() {
                let gamepad_id: usize = event.id.into();

                match event.event {
                    EventType::Connected => {
                        let gamepad = gilrs.gamepad(event.id);
                        let name = gamepad.name().to_string();

                        if gamepad.mapping_source() != MappingSource::SdlMappings {
                            log::info!(
                                "Ignoring non-gamepad device: {} (id={}) mapping={:?}",
                                name,
                                gamepad_id,
                                gamepad.mapping_source()
                            );
                        } else {
                            log::info!("Controller connected: {} (id={})", name, gamepad_id);

                            // insert() returns false for gilrs's synthetic startup
                            // events (pads already connected at launch). Those are
                            // already counted in the seed above, so skip the Tauri
                            // event to avoid double-counting on the frontend.
                            let is_new = connected_ids.insert(gamepad_id);
                            if let Some(state) = app_handle.try_state::<AppState>() {
                                if let Ok(mut count) = state.controller_count.lock() {
                                    *count = connected_ids.len();
                                }
                            }

                            if is_new {
                                let _ = app_handle.emit(
                                    "controller_connected",
                                    ControllerConnectionPayload {
                                        gamepad_id,
                                        name,
                                        connected: true,
                                    },
                                );
                            }
                        }
                    }

                    EventType::Disconnected => {
                        let name = gilrs.gamepad(event.id).name().to_string();
                        log::info!("Controller disconnected: {} (id={})", name, gamepad_id);

                        held_actions.retain(|(gp, _), _| *gp != gamepad_id);
                        connected_ids.remove(&gamepad_id);
                        if let Some(state) = app_handle.try_state::<AppState>() {
                            if let Ok(mut count) = state.controller_count.lock() {
                                *count = connected_ids.len();
                            }
                        }

                        let _ = app_handle.emit(
                            "controller_disconnected",
                            ControllerConnectionPayload {
                                gamepad_id,
                                name,
                                connected: false,
                            },
                        );
                    }

                    EventType::ButtonPressed(btn, _) => {
                        log::info!("Button pressed: {:?} (gamepad {})", btn, gamepad_id);

                        // Guide/Home button: always raise the launcher window directly in
                        // Rust so this path is independent of WebKit's background-tab
                        // throttling policy. If a game is running and not yet paused,
                        // pause it and focus the launcher. If already paused (in-game
                        // menu is open), skip focus_launcher entirely so it doesn't race
                        // with the focus_process call that resume() issues.
                        if btn == Button::Mode {
                            let already_paused = app_handle
                                .try_state::<AppState>()
                                .map(|s| {
                                    let running = s.game_process.is_running();
                                    let paused = s.game_process.is_paused();
                                    log::info!("Mode pressed — running={running} paused={paused}");
                                    if running && !paused {
                                        let _ = s.game_process.pause();
                                        shared.set_status(LauncherStatus::Overlay);
                                    }
                                    paused
                                })
                                .unwrap_or(false);

                            if !already_paused {
                                crate::window_utils::focus_launcher(&app_handle);
                            }
                        }

                        if let Some(action) = map_button(btn) {
                            log::debug!("Controller input: {} -> {}", gamepad_id, action);
                            let _ = app_handle.emit(
                                "controller_input",
                                ControllerInputPayload {
                                    action: action.to_string(),
                                    gamepad_id,
                                },
                            );
                            *shared.last_input.lock().unwrap() = chrono::Utc::now();
                            shared.trigger_publish();
                            if is_repeatable(action) {
                                held_actions.insert((gamepad_id, action.to_string()), (now, now));
                            }
                        }
                    }

                    EventType::ButtonReleased(btn, _) => {
                        if let Some(action) = map_button(btn) {
                            held_actions.remove(&(gamepad_id, action.to_string()));
                        }
                    }

                    EventType::AxisChanged(axis, value, _) => {
                        // On the controllers we test against (Xbox One/Series
                        // pads via xpadneo and DualShock 4 via hid-sony) gilrs
                        // 0.11 reports LeftStickY with positive = stick pushed
                        // *up* and negative = pushed *down*, so the on-screen
                        // selection moved opposite to the user's hand. Map
                        // negative → nav_down and positive → nav_up so the
                        // motion matches the physical stick direction.
                        let (axis_key, neg_action, pos_action) = match axis {
                            Axis::LeftStickX => ("x", "nav_left", "nav_right"),
                            Axis::LeftStickY => ("y", "nav_down", "nav_up"),
                            _ => continue,
                        };

                        let new_dir = if value < -deadzone {
                            Some(neg_action)
                        } else if value > deadzone {
                            Some(pos_action)
                        } else {
                            None
                        };

                        let prev = axis_triggered.entry((gamepad_id, axis_key)).or_insert(None);
                        let new_dir_owned = new_dir.map(String::from);

                        if *prev != new_dir_owned {
                            if let Some(old_action) = prev.as_ref() {
                                held_actions.remove(&(gamepad_id, old_action.clone()));
                            }
                            *prev = new_dir_owned.clone();
                            if let Some(action) = new_dir_owned {
                                held_actions.insert((gamepad_id, action.clone()), (now, now));
                                let _ = app_handle.emit(
                                    "controller_input",
                                    ControllerInputPayload { action, gamepad_id },
                                );
                                *shared.last_input.lock().unwrap() = chrono::Utc::now();
                                shared.trigger_publish();
                            }
                        }
                    }

                    _ => {}
                }
            }

            for ((gp_id, action), (first_pressed, last_emitted)) in &mut held_actions {
                let elapsed_total = now.duration_since(*first_pressed).as_millis();
                let elapsed_since_last = now.duration_since(*last_emitted).as_millis();
                if elapsed_total >= REPEAT_INITIAL_DELAY_MS
                    && elapsed_since_last >= REPEAT_INTERVAL_MS
                {
                    *last_emitted = now;
                    let _ = app_handle.emit(
                        "controller_input",
                        ControllerInputPayload {
                            action: action.clone(),
                            gamepad_id: *gp_id,
                        },
                    );
                    *shared.last_input.lock().unwrap() = chrono::Utc::now();
                    shared.trigger_publish();
                }
            }

            std::thread::sleep(std::time::Duration::from_millis(8));
        }
    });
}

fn map_button(btn: Button) -> Option<&'static str> {
    match btn {
        Button::South => Some("a"),
        Button::East => Some("b"),
        Button::West => Some("x"),
        Button::North => Some("y"),
        Button::LeftTrigger => Some("lb"),
        Button::RightTrigger => Some("rb"),
        // Guide/Xbox logo button — only reported with xpadneo or on kernels that
        // expose BTN_MODE. Button::Start (≡ Menu) is the reliable fallback.
        Button::Mode | Button::Start => Some("home"),
        Button::DPadLeft => Some("nav_left"),
        Button::DPadRight => Some("nav_right"),
        Button::DPadUp => Some("nav_up"),
        Button::DPadDown => Some("nav_down"),
        _ => None,
    }
}
