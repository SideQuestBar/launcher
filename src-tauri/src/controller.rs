// SPDX-License-Identifier: GPL-3.0-or-later
use crate::mqtt_state::SharedLauncherState;
use crate::types::{ControllerConnectionPayload, ControllerInputPayload, LauncherStatus};
use crate::util::lock_or_recover;
use crate::AppState;
use gilrs::ff::{BaseEffect, BaseEffectType, Effect, EffectBuilder, Repeat, Replay, Ticks};
use gilrs::{Axis, Button, EventType, GamepadId, Gilrs, MappingSource};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager};

const REPEAT_INITIAL_DELAY_MS: u128 = 400;
const REPEAT_INTERVAL_MS: u128 = 100;
/// An input held for longer is a stick that doesn't return to its centre, or a
/// stuck button, and says nothing about somebody being there.
const STUCK_AFTER_MS: u128 = 2 * 60 * 1000;

/// How long after a Guide press the next one is taken for the same.
const GUIDE_SETTLE: Duration = Duration::from_millis(500);

/// Strength of the low-frequency (heavy, "strong") rumble motor
/// (0..=u16::MAX). Deliberately 0: the heavy motor is overkill for a
/// 20 ms nav tick. Kept as a named constant so re-enabling it is a
/// one-line tuning change.
const RUMBLE_STRONG_MAGNITUDE: u16 = 0;
/// Strength of the high-frequency (light, "weak") rumble motor - the only
/// motor driven for nav feedback.
const RUMBLE_WEAK_MAGNITUDE: u16 = 20_000;
/// Duration in ms of the navigation-feedback rumble. Short enough that
/// holding the stick to auto-repeat doesn't turn the pad into a sustained
/// vibrator.
const RUMBLE_DURATION_MS: u32 = 20;
/// Both motors of the screenshot confirmation pulse.
const PULSE_MAGNITUDE: u16 = 30_000;
const PULSE_DURATION_MS: u32 = 150;

/// Build a single nav-feedback rumble effect bound to one gamepad.
///
/// gilrs auto-stops a played effect when its `Effect` handle is dropped,
/// so the caller MUST keep the returned effect alive for as long as it
/// wants to fire rumble on that pad. Returns `None` for pads whose
/// driver / firmware doesn't expose force-feedback (most third-party
/// knockoffs, virtual pads, keyboards-mapped-as-pads); the controller
/// thread silently skips rumble on those.
///
/// Note on `repeat()` - `EffectBuilder::new()` defaults `Repeat::Infinitely`,
/// which combined with the long-lived cached `Effect` would buzz the pad
/// forever after the first nav. Explicitly bound the repeat to the same
/// duration as `play_for` so each `play()` call fires exactly one pulse.
fn build_rumble_effect(gilrs: &mut Gilrs, gamepad_id: GamepadId) -> Option<Effect> {
    build_effect(
        gilrs,
        gamepad_id,
        RUMBLE_STRONG_MAGNITUDE,
        RUMBLE_WEAK_MAGNITUDE,
        RUMBLE_DURATION_MS,
    )
}

/// The confirmation pulse (a screenshot was taken): longer and stronger than
/// the nav tick, so it is felt mid-game.
fn build_pulse_effect(gilrs: &mut Gilrs, gamepad_id: GamepadId) -> Option<Effect> {
    build_effect(
        gilrs,
        gamepad_id,
        PULSE_MAGNITUDE,
        PULSE_MAGNITUDE,
        PULSE_DURATION_MS,
    )
}

fn build_effect(
    gilrs: &mut Gilrs,
    gamepad_id: GamepadId,
    strong: u16,
    weak: u16,
    duration_ms: u32,
) -> Option<Effect> {
    let scheduling = Replay {
        play_for: Ticks::from_ms(duration_ms),
        ..Default::default()
    };

    // Try the dual-motor effect first - works on Xbox / DualShock / xpadneo.
    let dual = EffectBuilder::new()
        .add_effect(BaseEffect {
            kind: BaseEffectType::Strong { magnitude: strong },
            scheduling,
            envelope: Default::default(),
        })
        .add_effect(BaseEffect {
            kind: BaseEffectType::Weak { magnitude: weak },
            scheduling,
            envelope: Default::default(),
        })
        .repeat(Repeat::For(Ticks::from_ms(duration_ms)))
        .gamepads(&[gamepad_id])
        .finish(gilrs);

    match dual {
        Ok(eff) => return Some(eff),
        Err(e) => {
            log::info!(
                "Dual-motor rumble unavailable for gamepad {:?}: {} - falling back to single-channel",
                gamepad_id,
                e
            );
        }
    }

    // Fall back to a single Strong-only effect - some cheap pads (GameSir
    // Lite, generic USB controllers) only expose one rumble channel and
    // reject the dual-effect builder. Trying Strong-only here covers the
    // common case; if even that fails, the pad really has no FF support.
    let single = EffectBuilder::new()
        .add_effect(BaseEffect {
            kind: BaseEffectType::Strong { magnitude: strong },
            scheduling,
            envelope: Default::default(),
        })
        .repeat(Repeat::For(Ticks::from_ms(duration_ms)))
        .gamepads(&[gamepad_id])
        .finish(gilrs);

    match single {
        Ok(eff) => Some(eff),
        Err(e) => {
            log::info!(
                "Rumble unavailable for gamepad {:?}: {} - vibration silently disabled for this pad",
                gamepad_id,
                e
            );
            None
        }
    }
}

/// Fire one rumble pulse on a previously-built effect. The effect's
/// `play_for` value drives how long the rumble lasts; `play()` just
/// triggers the start. Errors are logged at debug only - gilrs returns
/// `Err` on transient queue-full conditions which we don't care about.
fn play_rumble(effect: &Effect, gamepad_id: GamepadId) {
    if let Err(e) = effect.play() {
        log::debug!("rumble play failed (gamepad {:?}): {}", gamepad_id, e);
    }
}

/// Whether an emitted action should trigger nav-feedback rumble. Limited
/// to the navigation buttons - `a`/`b`/`x`/`y`/`home` are deliberate
/// menu-action presses where rumble would feel like the pad acknowledging
/// a launch or a confirmation, which is misleading. Scrolling doesn't move
/// the selection.
fn is_nav_action(action: &str) -> bool {
    matches!(
        action,
        "nav_left" | "nav_right" | "nav_up" | "nav_down" | "lb" | "rb"
    )
}

fn is_repeatable(action: &str) -> bool {
    is_nav_action(action) || matches!(action, "scroll_up" | "scroll_down")
}

/// Whether nav-feedback rumble should fire right now. Suppressed while a
/// game is running, launching, or being shut down - the user doesn't want
/// the launcher's haptic feedback bleeding through into gameplay or the
/// in-game menu, and several games use rumble themselves so the launcher's
/// pulse fights theirs. Only fires in `Idle` or `Menu` (the carousel /
/// settings screens), where a brief tick is helpful nav feedback.
fn rumble_allowed_in_state(state: &SharedLauncherState) -> bool {
    let status = match state.launcher_status.lock() {
        Ok(s) => s.clone(),
        Err(_) => return false,
    };
    matches!(status, LauncherStatus::Idle | LauncherStatus::Menu)
}

/// Whether to count this device toward the connected-gamepad total.
///
/// Filtering on `MappingSource` alone never works on its own: pads
/// without an SDL community mapping show up as `Driver` only (which
/// `SdlMappings`-only filters drop, leaving the count at 0), and
/// keyboards / motion sensors / battery sub-devices alongside a real
/// pad also show up as `Driver` (which non-`None` filters wave through,
/// double-counting).
///
/// The robust signal is **whether the device actually exposes gamepad
/// buttons**. A real pad always has at least one of South / East /
/// DPadUp mapped - gilrs reports `Some(code)` for those when the
/// kernel descriptor advertises them. Sub-devices the kernel exposes
/// alongside the pad (motion sensor, touchpad, battery, …) get a
/// `Driver` mapping too, but they don't have face / dpad buttons, so
/// the button check filters them out cleanly regardless of mapping
/// source.
fn is_real_gamepad(gp: &gilrs::Gamepad<'_>) -> bool {
    if !gp.is_connected() {
        return false;
    }
    if matches!(gp.mapping_source(), MappingSource::None) {
        return false;
    }
    gp.button_code(Button::South).is_some()
        || gp.button_code(Button::East).is_some()
        || gp.button_code(Button::DPadUp).is_some()
        || gp.button_code(Button::DPadDown).is_some()
}

/// Drops every trace of `gamepad_id` from the per-device state maps and
/// reports whether the device was one we had counted as connected.
///
/// The return value gates the `controller_disconnected` event: sub-devices
/// filtered out by [`is_real_gamepad`] at connect time (motion sensors,
/// touchpads, battery nodes) never produced a `controller_connected`, so
/// emitting a disconnect for them desyncs any frontend that pairs the two.
///
/// `axis_triggered` used to be left untouched, so a pad that disconnected
/// mid-deflection left a stale direction behind; the gilrs id is reused by the
/// next pad plugged in, whose first push in that same direction would then be
/// debounced away as "no change".
///
/// Generic over the rumble-effect value only so tests can call it without
/// constructing a real gilrs `Effect` (which needs live hardware).
fn forget_gamepad<E>(
    gamepad_id: usize,
    connected_ids: &mut HashSet<usize>,
    held_actions: &mut HashMap<(usize, String), (Instant, Instant)>,
    axis_triggered: &mut HashMap<(usize, &'static str), Option<String>>,
    rumble_effects: &mut HashMap<usize, E>,
) -> bool {
    held_actions.retain(|(gp, _), _| *gp != gamepad_id);
    axis_triggered.retain(|(gp, _), _| *gp != gamepad_id);
    // Dropping the cached Effect releases the kernel FF slot, freeing it for
    // the next pad that occupies the same gilrs id.
    rumble_effects.remove(&gamepad_id);
    connected_ids.remove(&gamepad_id)
}

pub fn spawn_controller_thread(
    app_handle: tauri::AppHandle,
    shared: Arc<SharedLauncherState>,
    deadzone: f32,
    vibration_enabled: Arc<AtomicBool>,
    vibration_suppressed: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
    feedback_pulse: Arc<AtomicBool>,
) -> std::thread::JoinHandle<()> {
    // Clamp into a sane range - a deadzone of 1.0 would silence the stick
    // entirely (axis values are in [-1.0, 1.0]); 0.0 means "no deadzone"
    // which is fine in principle but rarely what a user wants to type.
    let deadzone = deadzone.clamp(0.0, 0.99);
    log::info!("Controller stick deadzone: ±{:.2}", deadzone);
    std::thread::spawn(move || {
        // `shutdown` is polled once per outer loop iteration (every 8 ms).
        // When the Tauri runtime signals exit, the controller thread drops
        // its gilrs handle (releasing the kernel device fds) and returns.
        let mut gilrs = match Gilrs::new() {
            Ok(g) => g,
            Err(e) => {
                log::error!("Failed to initialize gilrs: {}", e);
                return;
            }
        };

        // Seed the initial count from already-connected gamepads so the backend
        // count is correct before the frontend registers its event listeners.
        // The filter is "device has at least one gamepad button mapped" -
        // see `is_real_gamepad` for why a mapping-source filter alone isn't
        // reliable.
        let mut connected_ids: HashSet<usize> = gilrs
            .gamepads()
            .inspect(|(id, gp)| {
                let n: usize = (*id).into();
                log::info!(
                    "gilrs device at startup: id={} name={:?} os_name={:?} mapping={:?} \
                     has_south={} has_east={} has_dpad_up={} connected={}",
                    n,
                    gp.name(),
                    gp.os_name(),
                    gp.mapping_source(),
                    gp.button_code(Button::South).is_some(),
                    gp.button_code(Button::East).is_some(),
                    gp.button_code(Button::DPadUp).is_some(),
                    gp.is_connected(),
                );
            })
            .filter(|(_, gp)| is_real_gamepad(gp))
            .map(|(id, _)| id.into())
            .collect();
        log::info!(
            "Initial gamepad count after filter: {}",
            connected_ids.len()
        );
        if let Some(state) = app_handle.try_state::<AppState>() {
            state
                .controller_count
                .store(connected_ids.len(), Ordering::Relaxed);
        }

        // Track axis state per (gamepad, axis) to debounce direction changes
        let mut axis_triggered: HashMap<(usize, &'static str), Option<String>> = HashMap::new();
        let mut trigger_axes: HashMap<usize, TriggerAxis> = HashMap::new();
        let mut guide = GuideGate::default();

        // (gamepad_id, action) -> (first_pressed, last_emitted) for auto-repeat
        let mut held_actions: HashMap<(usize, String), (Instant, Instant)> = HashMap::new();

        // One persistent rumble effect per connected gamepad. gilrs auto-stops
        // an Effect when its handle drops, so the cache is what keeps the
        // rumble alive long enough for the kernel to actually buzz the pad.
        // Built lazily on first emit (some devices don't enumerate FF caps
        // until after the first input event) and torn down on disconnect.
        let mut rumble_effects: HashMap<usize, Effect> = HashMap::new();
        let mut pulse_effects: HashMap<usize, (GamepadId, Effect)> = HashMap::new();

        // Eagerly try to build a rumble effect for every gamepad already
        // connected at launch. Pads that don't support FF return None and
        // get skipped - `play_rumble` is only called when the cache hits.
        for id in connected_ids.iter().copied() {
            // gilrs identifies gamepads via GamepadId, which is opaque but
            // round-trips through usize via From/Into. We need the
            // GamepadId to build the effect.
            let gid: GamepadId = match gilrs.gamepads().find(|(g, _)| {
                let n: usize = (*g).into();
                n == id
            }) {
                Some((g, _)) => g,
                None => continue,
            };
            if let Some(eff) = build_rumble_effect(&mut gilrs, gid) {
                rumble_effects.insert(id, eff);
            }
            if let Some(eff) = build_pulse_effect(&mut gilrs, gid) {
                pulse_effects.insert(id, (gid, eff));
            }
        }

        loop {
            if shutdown.load(Ordering::Relaxed) {
                log::info!("Controller thread: shutdown signal received, exiting");
                return;
            }
            let now = Instant::now();

            while let Some(event) = gilrs.next_event() {
                let gamepad_id: usize = event.id.into();

                match event.event {
                    EventType::Connected => {
                        let gamepad = gilrs.gamepad(event.id);
                        let name = gamepad.name().to_string();

                        if !is_real_gamepad(&gamepad) {
                            log::info!(
                                "Ignoring non-gamepad device: {} (id={}) mapping={:?} south={} east={} dpad_up={}",
                                name,
                                gamepad_id,
                                gamepad.mapping_source(),
                                gamepad.button_code(Button::South).is_some(),
                                gamepad.button_code(Button::East).is_some(),
                                gamepad.button_code(Button::DPadUp).is_some(),
                            );
                        } else {
                            log::info!("Controller connected: {} (id={})", name, gamepad_id);

                            // insert() returns false for gilrs's synthetic startup
                            // events (pads already connected at launch). Those are
                            // already counted in the seed above, so skip the Tauri
                            // event to avoid double-counting on the frontend.
                            let is_new = connected_ids.insert(gamepad_id);
                            if let Some(state) = app_handle.try_state::<AppState>() {
                                state
                                    .controller_count
                                    .store(connected_ids.len(), Ordering::Relaxed);
                            }
                            // A disconnect can't raise a session's maximum,
                            // so only connects are reported.
                            crate::remote::on_controller_count(&app_handle, connected_ids.len());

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

                            // Build the rumble effect for this pad. Built
                            // even when vibration is currently disabled so
                            // toggling on at runtime works without a
                            // reconnect - the per-event flag check still
                            // gates whether `play_rumble` actually fires.
                            if let std::collections::hash_map::Entry::Vacant(e) =
                                rumble_effects.entry(gamepad_id)
                            {
                                if let Some(eff) = build_rumble_effect(&mut gilrs, event.id) {
                                    e.insert(eff);
                                }
                            }
                            if let std::collections::hash_map::Entry::Vacant(e) =
                                pulse_effects.entry(gamepad_id)
                            {
                                if let Some(eff) = build_pulse_effect(&mut gilrs, event.id) {
                                    e.insert((event.id, eff));
                                }
                            }
                        }
                    }

                    EventType::Disconnected => {
                        let name = gilrs.gamepad(event.id).name().to_string();
                        log::info!("Controller disconnected: {} (id={})", name, gamepad_id);

                        let was_counted = forget_gamepad(
                            gamepad_id,
                            &mut connected_ids,
                            &mut held_actions,
                            &mut axis_triggered,
                            &mut rumble_effects,
                        );
                        pulse_effects.remove(&gamepad_id);
                        trigger_axes.remove(&gamepad_id);
                        if let Some(state) = app_handle.try_state::<AppState>() {
                            state
                                .controller_count
                                .store(connected_ids.len(), Ordering::Relaxed);
                        }

                        if was_counted {
                            let _ = app_handle.emit(
                                "controller_disconnected",
                                ControllerConnectionPayload {
                                    gamepad_id,
                                    name,
                                    connected: false,
                                },
                            );
                        }
                    }

                    EventType::ButtonPressed(btn, _) => {
                        log::debug!("Button pressed: {:?} (gamepad {})", btn, gamepad_id);

                        let in_play = app_handle
                            .try_state::<AppState>()
                            .is_some_and(|s| s.game_process.in_play());
                        let has_guide = gilrs.gamepad(event.id).button_code(Button::Mode).is_some();
                        let locked = *lock_or_recover(&shared.locked);
                        let (raise, action) = press(btn, has_guide, in_play, locked);
                        let toggles_menu = action == Some("home");
                        if toggles_menu && !guide.accepts(Instant::now()) {
                            log::info!(
                                "{btn:?} pressed again right away (gamepad {gamepad_id}) - ignored"
                            );
                            continue;
                        }

                        // Guide/Home button: always raise the launcher window directly in
                        // Rust so this path is independent of WebKit's background-tab
                        // throttling policy. If a game is running and not yet paused,
                        // pause it and focus the launcher. If already paused (in-game
                        // menu is open), skip focus_launcher entirely so it doesn't race
                        // with the focus_process call that resume() issues.
                        if raise {
                            let already_paused = app_handle
                                .try_state::<AppState>()
                                .map(|s| {
                                    let running = s.game_process.is_running();
                                    let paused = s.game_process.is_paused();
                                    log::info!(
                                        "{btn:?} pressed - running={running} paused={paused}"
                                    );
                                    if running && !paused {
                                        // First, for a game that gets its process
                                        // just now (`freeze_started_game`).
                                        shared.set_status(LauncherStatus::Overlay);
                                        let _ = s.game_process.pause();
                                    }
                                    paused
                                })
                                .unwrap_or(false);

                            if !already_paused {
                                crate::window_utils::focus_launcher(&app_handle);
                            }
                        }

                        if let Some(action) = action {
                            log::debug!("Controller input: {} -> {}", gamepad_id, action);
                            let _ = app_handle.emit(
                                "controller_input",
                                ControllerInputPayload {
                                    action: action.to_string(),
                                    gamepad_id,
                                },
                            );
                            shared.bump_last_input();
                            if is_nav_action(action)
                                && vibration_enabled.load(Ordering::Relaxed)
                                && !vibration_suppressed.load(Ordering::Relaxed)
                                && rumble_allowed_in_state(&shared)
                            {
                                if let Some(eff) = rumble_effects.get(&gamepad_id) {
                                    play_rumble(eff, event.id);
                                }
                            }
                            if is_repeatable(action) {
                                held_actions.insert((gamepad_id, action.to_string()), (now, now));
                            }
                        }
                        if toggles_menu {
                            guide.done(Instant::now());
                        }
                    }

                    EventType::ButtonReleased(btn, _) => {
                        if let Some(action) = map_button(btn) {
                            held_actions.remove(&(gamepad_id, action.to_string()));
                        }
                    }

                    EventType::AxisChanged(Axis::RightZ, value, _) => {
                        if !right_z_is_trigger(&gilrs.gamepad(event.id)) {
                            continue;
                        }
                        if trigger_axes.entry(gamepad_id).or_default().update(value) {
                            log::debug!("Controller input: {gamepad_id} -> rt (trigger axis)");
                            let _ = app_handle.emit(
                                "controller_input",
                                ControllerInputPayload {
                                    action: "rt".to_string(),
                                    gamepad_id,
                                },
                            );
                            shared.bump_last_input();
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
                        let Some((axis_key, neg_action, pos_action)) = axis_actions(axis) else {
                            continue;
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
                                let navigates = is_nav_action(&action);
                                held_actions.insert((gamepad_id, action.clone()), (now, now));
                                let _ = app_handle.emit(
                                    "controller_input",
                                    ControllerInputPayload { action, gamepad_id },
                                );
                                shared.bump_last_input();
                                // Stick direction-change counts as a nav, but
                                // still gated on the rumble-allowed state so
                                // the pad doesn't buzz mid-game.
                                if navigates
                                    && vibration_enabled.load(Ordering::Relaxed)
                                    && !vibration_suppressed.load(Ordering::Relaxed)
                                    && rumble_allowed_in_state(&shared)
                                {
                                    if let Some(eff) = rumble_effects.get(&gamepad_id) {
                                        play_rumble(eff, event.id);
                                    }
                                }
                            }
                        }
                    }

                    _ => {}
                }
            }

            if feedback_pulse.swap(false, Ordering::Relaxed)
                && vibration_enabled.load(Ordering::Relaxed)
            {
                for (gid, eff) in pulse_effects.values() {
                    play_rumble(eff, *gid);
                }
            }

            for ((gp_id, action), (first_pressed, last_emitted)) in &mut held_actions {
                if repeats(
                    now.duration_since(*first_pressed).as_millis(),
                    now.duration_since(*last_emitted).as_millis(),
                ) {
                    *last_emitted = now;
                    let _ = app_handle.emit(
                        "controller_input",
                        ControllerInputPayload {
                            action: action.clone(),
                            gamepad_id: *gp_id,
                        },
                    );
                    shared.bump_last_input();
                }
            }

            std::thread::sleep(std::time::Duration::from_millis(8));
        }
    })
}

/// Whether an input held for `held_ms` is due again, `since_last_ms` after it
/// was last sent.
fn repeats(held_ms: u128, since_last_ms: u128) -> bool {
    (REPEAT_INITIAL_DELAY_MS..STUCK_AFTER_MS).contains(&held_ms)
        && since_last_ms >= REPEAT_INTERVAL_MS
}

/// An analog trigger that arrives as an axis instead of a button.
///
/// gilrs only turns the right trigger into `Button::RightTrigger2` for pads
/// its mapping database knows. Any other pad (an Xbox controller whose
/// xpadneo version isn't listed, for one) reports it as `Axis::RightZ`, and
/// the trigger did nothing at all. The range isn't known up front (0..1 or
/// -1..1 with -1 at rest), so the lowest value seen counts as released.
#[derive(Debug, Default)]
struct TriggerAxis {
    rest: f32,
    pressed: bool,
}

impl TriggerAxis {
    const PRESS: f32 = 0.75;
    const RELEASE: f32 = 0.5;

    /// Feeds an axis value; true when the trigger just went down.
    fn update(&mut self, value: f32) -> bool {
        self.rest = self.rest.min(value);
        let travel = (value - self.rest) / (1.0 - self.rest).max(f32::EPSILON);
        if !self.pressed && travel >= Self::PRESS {
            self.pressed = true;
            return true;
        }
        if self.pressed && travel <= Self::RELEASE {
            self.pressed = false;
        }
        false
    }
}

/// Whether `Axis::RightZ` of this pad is a trigger. On unmapped generic pads
/// the same kernel axis can be the right stick; those have no separate right
/// stick axis, which is how the two are told apart.
fn right_z_is_trigger(gamepad: &gilrs::Gamepad<'_>) -> bool {
    gamepad
        .axis_code(Axis::RightStickY)
        .is_some_and(|code| gamepad.deadzone(code).is_some())
}

fn map_button(btn: Button) -> Option<&'static str> {
    match btn {
        Button::South => Some("a"),
        Button::East => Some("b"),
        Button::West => Some("y"),
        Button::North => Some("x"),
        Button::LeftTrigger => Some("lb"),
        Button::RightTrigger => Some("rb"),
        // Guide/Xbox logo button - only reported with xpadneo or on kernels that
        // expose BTN_MODE. Button::Start (≡ Menu) is the reliable fallback, see
        // `press` for what it is during a game.
        Button::Mode | Button::Start => Some("home"),
        // View / Back: the player panel (sign in by QR, sign out).
        Button::Select => Some("view"),
        // Right trigger: favourite the selected game.
        Button::RightTrigger2 => Some("rt"),
        // Right stick pressed in: the leaderboard's next period.
        Button::RightThumb => Some("rs"),
        Button::DPadLeft => Some("nav_left"),
        Button::DPadRight => Some("nav_right"),
        Button::DPadUp => Some("nav_up"),
        Button::DPadDown => Some("nav_down"),
        _ => None,
    }
}

/// What a button press does: whether it raises the launcher (freezing a running
/// game first), and the action the page gets.
///
/// Most games use Start, so during play it is the game's own. Only on a pad
/// that has no Guide button is it the way to the in-game menu. The page still
/// hears of it: somebody is playing.
fn press(
    btn: Button,
    pad_has_guide: bool,
    in_play: bool,
    locked: bool,
) -> (bool, Option<&'static str>) {
    match btn {
        // The page ignores its input: nobody could resume the game.
        _ if locked => (false, map_button(btn)),
        Button::Start if in_play && pad_has_guide => (false, Some("start")),
        Button::Start if in_play => (true, Some("home")),
        _ => (btn == Button::Mode, map_button(btn)),
    }
}

/// Guide opens the in-game menu and closes it again, so a press that arrives
/// twice only makes it flash: from a button that bounces, from a controller
/// that is there a second time (Steam's virtual one), or from somebody who
/// pressed again because raising the window took a moment. Such a press waits in
/// gilrs' queue meanwhile, which is why the time counts from when the last one
/// was dealt with.
#[derive(Debug, Default)]
struct GuideGate {
    last_done: Option<Instant>,
}

impl GuideGate {
    fn accepts(&self, now: Instant) -> bool {
        self.last_done
            .is_none_or(|done| now.duration_since(done) >= GUIDE_SETTLE)
    }

    fn done(&mut self, now: Instant) {
        self.last_done = Some(now);
    }
}

/// The actions of a stick axis, as (key, negative side, positive side). The
/// left stick moves the selection, the right one scrolls what is next to it
/// (the in-game menu); its X axis has no action.
fn axis_actions(axis: Axis) -> Option<(&'static str, &'static str, &'static str)> {
    match axis {
        Axis::LeftStickX => Some(("x", "nav_left", "nav_right")),
        Axis::LeftStickY => Some(("y", "nav_down", "nav_up")),
        Axis::RightStickY => Some(("ry", "scroll_down", "scroll_up")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A stick that no longer returned to the centre counted as somebody at the
    // cabinet: no slideshow, no "Still there?", no player signed out.
    #[test]
    fn a_stuck_input_stops_repeating() {
        assert!(!repeats(399, 399));
        assert!(repeats(400, 400));
        assert!(!repeats(450, 50));
        assert!(repeats(90_000, 100));
        assert!(!repeats(120_000, 100));
        assert!(!repeats(3_600_000, 3_480_000));
    }

    // One press that arrived twice opened the in-game menu and closed it again.
    #[test]
    fn a_guide_press_that_arrives_twice_counts_once() {
        let mut guide = GuideGate::default();
        let pressed = Instant::now();
        assert!(guide.accepts(pressed));
        // Raising the window took 300 ms; the second one waited for that.
        let done = pressed + Duration::from_millis(300);
        guide.done(done);
        assert!(!guide.accepts(done));
        assert!(!guide.accepts(done + Duration::from_millis(499)));
        // An ignored press doesn't start the wait again.
        assert!(guide.accepts(done + Duration::from_millis(500)));
    }

    // UNIT-R-09: button-to-action mapping table.

    #[test]
    fn map_button_covers_face_buttons() {
        assert_eq!(map_button(Button::South), Some("a"));
        assert_eq!(map_button(Button::East), Some("b"));
        assert_eq!(map_button(Button::West), Some("y"));
        assert_eq!(map_button(Button::North), Some("x"));
    }

    #[test]
    fn a_trigger_axis_resting_at_minus_one_presses_once_per_pull() {
        let mut t = TriggerAxis::default();
        // First movement off the rest position.
        assert!(!t.update(-0.98));
        assert!(!t.update(0.0));
        // 75 % of the way from -0.98 to 1.
        assert!(t.update(0.6));
        // Held and pulled further: no repeat.
        assert!(!t.update(1.0));
        assert!(!t.update(0.7));
        // Released, then pulled again.
        assert!(!t.update(-1.0));
        assert!(t.update(0.9));
    }

    #[test]
    fn a_trigger_axis_resting_at_zero_presses_at_three_quarters() {
        let mut t = TriggerAxis::default();
        assert!(!t.update(0.3));
        assert!(!t.update(0.7));
        assert!(t.update(0.8));
        assert!(!t.update(0.6));
        assert!(!t.update(0.4));
        assert!(t.update(0.76));
    }

    #[test]
    fn map_button_covers_bumpers() {
        assert_eq!(map_button(Button::LeftTrigger), Some("lb"));
        assert_eq!(map_button(Button::RightTrigger), Some("rb"));
    }

    #[test]
    fn map_button_treats_mode_and_start_as_home() {
        // Start is the documented fallback when the kernel doesn't expose
        // BTN_MODE (no xpadneo / no Guide button).
        assert_eq!(map_button(Button::Mode), Some("home"));
        assert_eq!(map_button(Button::Start), Some("home"));
    }

    // Most games use Start. It reached the page as `home`, which opened a menu
    // behind the game, and the next press resumed a game nobody had paused.
    #[test]
    fn start_belongs_to_the_game_during_play() {
        assert_eq!(
            press(Button::Start, true, true, false),
            (false, Some("start"))
        );
        assert_eq!(press(Button::Mode, true, true, false), (true, Some("home")));
    }

    #[test]
    fn start_is_the_way_out_of_a_game_on_a_pad_without_a_guide_button() {
        assert_eq!(
            press(Button::Start, false, true, false),
            (true, Some("home"))
        );
    }

    // The page ignores every press while it is locked: a game frozen by one
    // could not be resumed on the station.
    #[test]
    fn guide_does_nothing_while_the_station_is_locked() {
        assert!(!press(Button::Mode, true, true, true).0);
        assert!(!press(Button::Start, false, true, true).0);
        assert!(!press(Button::Mode, true, false, true).0);
    }

    #[test]
    fn start_opens_and_closes_the_menus_of_the_launcher() {
        for pad_has_guide in [true, false] {
            assert_eq!(
                press(Button::Start, pad_has_guide, false, false),
                (false, Some("home"))
            );
        }
    }

    #[test]
    fn map_button_covers_dpad() {
        assert_eq!(map_button(Button::DPadLeft), Some("nav_left"));
        assert_eq!(map_button(Button::DPadRight), Some("nav_right"));
        assert_eq!(map_button(Button::DPadUp), Some("nav_up"));
        assert_eq!(map_button(Button::DPadDown), Some("nav_down"));
    }

    #[test]
    fn map_button_maps_the_player_buttons() {
        assert_eq!(map_button(Button::Select), Some("view"));
        assert_eq!(map_button(Button::RightTrigger2), Some("rt"));
    }

    #[test]
    fn map_button_maps_the_right_stick_press() {
        assert_eq!(map_button(Button::RightThumb), Some("rs"));
        assert_eq!(map_button(Button::LeftThumb), None);
    }

    #[test]
    fn map_button_ignores_unmapped_buttons() {
        assert_eq!(map_button(Button::LeftTrigger2), None);
        assert_eq!(map_button(Button::Unknown), None);
    }

    // UNIT-R-07: axis-to-action conversion across ±0.0/±0.49/±0.5/±1.0.

    #[test]
    fn axis_y_matches_production_polarity() {
        // INPUT-05: on the hardware the production polling code uses,
        // gilrs reports Y-positive when the stick is pushed UP.
        assert_eq!(
            axis_actions(Axis::LeftStickY),
            Some(("y", "nav_down", "nav_up"))
        );
        assert_eq!(
            axis_actions(Axis::LeftStickX),
            Some(("x", "nav_left", "nav_right"))
        );
    }

    #[test]
    fn the_right_stick_scrolls_and_never_moves_the_selection() {
        let (_, down, up) = axis_actions(Axis::RightStickY).unwrap();
        assert_eq!((down, up), ("scroll_down", "scroll_up"));
        for action in [down, up] {
            assert!(is_repeatable(action) && !is_nav_action(action));
        }
        assert_eq!(axis_actions(Axis::RightStickX), None);
    }

    #[test]
    fn axis_unknown_returns_none() {
        // Triggers should be unmapped here (they go through Button::LeftTrigger).
        assert_eq!(axis_actions(Axis::LeftZ), None);
        assert_eq!(axis_actions(Axis::RightZ), None);
    }

    // UNIT-R-09 (cont.): is_nav_action and is_repeatable parity.

    #[test]
    fn nav_and_repeatable_share_the_same_action_set() {
        for a in ["nav_left", "nav_right", "nav_up", "nav_down", "lb", "rb"] {
            assert!(is_nav_action(a), "{a} must be a nav action");
            assert!(is_repeatable(a), "{a} must auto-repeat");
        }
        // INPUT-09: a/b/x/y/home must NOT auto-repeat.
        for a in ["a", "b", "x", "y", "home"] {
            assert!(!is_repeatable(a), "{a} must NOT auto-repeat");
            assert!(!is_nav_action(a), "{a} must NOT count as nav for rumble");
        }
    }

    // Disconnect bookkeeping (`forget_gamepad`).

    /// The per-device maps the controller loop keeps, seeded with pad 1
    /// (announced as connected) and pad 2 (a sub-device that never was).
    struct PadState {
        connected: HashSet<usize>,
        held: HashMap<(usize, String), (Instant, Instant)>,
        axis: HashMap<(usize, &'static str), Option<String>>,
        rumble: HashMap<usize, ()>,
    }

    impl PadState {
        fn seeded() -> Self {
            let now = Instant::now();
            Self {
                connected: HashSet::from([1usize]),
                held: HashMap::from([
                    ((1usize, "nav_left".to_string()), (now, now)),
                    ((2usize, "nav_left".to_string()), (now, now)),
                ]),
                axis: HashMap::from([
                    ((1usize, "x"), Some("nav_left".to_string())),
                    ((1usize, "y"), Some("nav_up".to_string())),
                    ((2usize, "x"), Some("nav_right".to_string())),
                ]),
                rumble: HashMap::from([(1usize, ()), (2usize, ())]),
            }
        }

        fn forget(&mut self, gamepad_id: usize) -> bool {
            forget_gamepad(
                gamepad_id,
                &mut self.connected,
                &mut self.held,
                &mut self.axis,
                &mut self.rumble,
            )
        }

        fn has_state_for(&self, gamepad_id: usize) -> bool {
            self.axis.keys().any(|(gp, _)| *gp == gamepad_id)
                || self.held.keys().any(|(gp, _)| *gp == gamepad_id)
                || self.rumble.contains_key(&gamepad_id)
        }
    }

    #[test]
    fn forget_gamepad_reports_announced_device_and_prunes_only_its_state() {
        let mut pads = PadState::seeded();

        assert!(pads.forget(1));

        assert!(!pads.connected.contains(&1));
        // A stale axis direction left behind would debounce away the first
        // push of the next pad that inherits this gilrs id.
        assert!(!pads.has_state_for(1));
        // The other pad's state is untouched.
        assert_eq!(
            pads.axis.get(&(2usize, "x")),
            Some(&Some("nav_right".to_string()))
        );
        assert!(pads.held.contains_key(&(2usize, "nav_left".to_string())));
        assert!(pads.rumble.contains_key(&2));
    }

    #[test]
    fn forget_gamepad_reports_false_for_never_announced_device() {
        // A sub-device rejected by `is_real_gamepad` at connect time was never
        // added to `connected_ids` and never produced a `controller_connected`
        // event - emitting `controller_disconnected` for it desyncs a frontend
        // that pairs the two.
        let mut pads = PadState::seeded();
        assert!(!pads.forget(2));
        // State is still pruned even though no event is emitted.
        assert!(!pads.has_state_for(2));
    }
}
