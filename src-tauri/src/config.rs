use crate::types::{Category, Game};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MqttConfig {
    pub host: String,
    #[serde(default = "default_mqtt_port")]
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
    pub machine_id: Option<String>,
    /// Base topic prefix used for state and command topics. The full state
    /// topic is `<topic_prefix>/<machine_id>/state`. Default: `gamestation`.
    #[serde(default = "default_topic_prefix")]
    pub topic_prefix: String,
    /// Default QoS for publishes and subscriptions. One of `0`, `1`, `2`.
    /// Default: `1`.
    #[serde(default = "default_qos")]
    pub qos: u8,
    /// Publish Home Assistant MQTT-Discovery configuration messages on
    /// connect so HA auto-creates the launcher's entities. Default: `false`.
    #[serde(default)]
    pub discovery: bool,
    /// Discovery topic prefix. Must match Home Assistant's
    /// `mqtt.discovery_prefix`. Default: `homeassistant`.
    #[serde(default = "default_discovery_prefix")]
    pub discovery_prefix: String,
    /// Whether destructive system actions (`restart`, `reboot`, `shutdown`)
    /// received over MQTT should be honoured. Default: `true`.
    #[serde(default = "default_true")]
    pub allow_system_actions: bool,
}

fn default_mqtt_port() -> u16 {
    1883
}

fn default_topic_prefix() -> String {
    "gamestation".to_string()
}

fn default_qos() -> u8 {
    1
}

fn default_discovery_prefix() -> String {
    "homeassistant".to_string()
}

/// Global Proton runner configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtonConfig {
    /// Steam installation root. Expects `steamapps/common/<version>/proton` inside.
    #[serde(default = "default_steam_root")]
    pub steam_root: String,
    /// Proton version directory name under `steamapps/common/`.
    #[serde(default = "default_proton_version")]
    pub version: String,
    /// Directory where per-game Proton prefixes are created.
    #[serde(default = "default_proton_prefix_root")]
    pub prefix_root: String,
}

fn default_steam_root() -> String {
    "~/.steam/root".into()
}
fn default_proton_version() -> String {
    "Proton - Experimental".into()
}
fn default_proton_prefix_root() -> String {
    "~/.proton".into()
}

impl Default for ProtonConfig {
    fn default() -> Self {
        Self {
            steam_root: default_steam_root(),
            version: default_proton_version(),
            prefix_root: default_proton_prefix_root(),
        }
    }
}

/// Global PCSX2 runner configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pcsx2Config {
    /// Path to the PCSX2 binary or AppImage.
    #[serde(default = "default_pcsx2_app_image")]
    pub app_image: String,
    /// Default arguments passed before the ISO path. Per-game `extraArgs` override this.
    #[serde(default)]
    pub default_args: Vec<String>,
}

fn default_pcsx2_app_image() -> String {
    "pcsx2-qt".into()
}

impl Default for Pcsx2Config {
    fn default() -> Self {
        Self {
            app_image: default_pcsx2_app_image(),
            default_args: vec!["-bigpicture".into(), "-fullscreen".into()],
        }
    }
}

/// Global DuckStation runner configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DuckStationConfig {
    /// Path to the DuckStation binary or AppImage.
    #[serde(default = "default_duckstation_app_image")]
    pub app_image: String,
    /// Default arguments passed before the disc path. Per-game `extraArgs` override this.
    #[serde(default)]
    pub default_args: Vec<String>,
}

fn default_duckstation_app_image() -> String {
    "duckstation-qt".into()
}

impl Default for DuckStationConfig {
    fn default() -> Self {
        Self {
            app_image: default_duckstation_app_image(),
            default_args: vec!["-fullscreen".into()],
        }
    }
}

/// Global runner/emulator configuration. All sections are optional and fall back to defaults.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RunnersConfig {
    #[serde(default)]
    pub proton: ProtonConfig,
    #[serde(default)]
    pub pcsx2: Pcsx2Config,
    #[serde(default)]
    pub duckstation: DuckStationConfig,
}

fn default_true() -> bool {
    true
}

fn default_false() -> bool {
    false
}

fn default_launch_delay_secs() -> u32 {
    5
}

/// A small branding pill anchored to the top-centre of the screen.
/// At least one of `image` or `text` should be set.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotchConfig {
    /// URL to an image rendered inside the notch (supports `game-asset://`).
    pub image: Option<String>,
    /// Short text label rendered inside the notch.
    pub text: Option<String>,
}

/// Per-section toggles for the in-game menu (the menu shown when the user
/// presses Guide on a running game). Each entry defaults to visible; setting
/// the flag to `false` removes that item from the menu list. Resume Game and
/// Exit Game are always shown — the rest are launcher- and game-feature
/// toggles users can hide on a per-cabinet basis.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InGameMenuConfig {
    #[serde(default = "default_true")]
    pub show_settings: bool,
    #[serde(default = "default_true")]
    pub show_help: bool,
    #[serde(default = "default_true")]
    pub show_about_game: bool,
}

impl Default for InGameMenuConfig {
    fn default() -> Self {
        Self {
            show_settings: true,
            show_help: true,
            show_about_game: true,
        }
    }
}

/// Optional global UI feature flags. All fields default to permissive values.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiConfig {
    /// Restrict which language codes appear in the Settings menu.
    /// `null` (or omitted) means all built-in languages are available.
    #[serde(default)]
    pub languages: Option<Vec<String>>,
    /// Show the volume control in Settings. Default: true.
    #[serde(default = "default_true")]
    pub allow_volume_control: bool,
    /// Show the Restart option (system reboot) in the main menu. Default: true.
    #[serde(default = "default_true")]
    pub allow_restart: bool,
    /// Show the "Restart launcher" option in the **main** Settings menu.
    /// This is intentionally never shown in the in-game menu — it's a
    /// launcher-wide concern, not a per-game one. Default: true.
    #[serde(default = "default_true")]
    pub allow_restart_launcher: bool,
    /// Show the Shutdown option in the menu. Default: true.
    #[serde(default = "default_true")]
    pub allow_shutdown: bool,
    /// Show profile-related UI (avatar, sign-in, profile, log-out). Default: false.
    #[serde(default = "default_false")]
    pub enable_profiles: bool,
    /// Show a clock in the bottom-right corner of the launcher. Default: false.
    #[serde(default = "default_false")]
    pub show_clock: bool,
    /// Seconds to count down before launching a game. 0 disables the countdown. Default: 5.
    #[serde(default = "default_launch_delay_secs")]
    pub launch_delay_secs: u32,
    /// Show per-game playtime totals in the info panel. Persistence always happens; this only toggles the UI. Default: false.
    #[serde(default = "default_false")]
    pub enable_playtime_tracking: bool,
    /// Optional kiosk-style idle game slideshow. See `IdleModeConfig`.
    #[serde(default)]
    pub idle_mode: IdleModeConfig,
    /// In-game menu visibility flags. Defaults all-visible.
    #[serde(default)]
    pub in_game_menu: InGameMenuConfig,
    /// Optional branding notch anchored to the top-centre of the screen.
    #[serde(default)]
    pub notch: Option<NotchConfig>,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            languages: None,
            allow_volume_control: true,
            allow_restart: true,
            allow_restart_launcher: true,
            allow_shutdown: true,
            enable_profiles: false,
            in_game_menu: InGameMenuConfig::default(),
            show_clock: false,
            launch_delay_secs: default_launch_delay_secs(),
            enable_playtime_tracking: false,
            idle_mode: IdleModeConfig::default(),
            notch: None,
        }
    }
}

/// Idle-mode configuration. When `idle_timeout_secs > 0` and no input has
/// been received for that many seconds, two distinct things can happen:
///
/// - **No game running** → a full-screen slideshow of the configured games
///   fades in. Each slide picks a random screenshot (or falls back to the
///   background / cover image) and overlays the game's logo or title
///   together with metadata. A constant `bottom_label` text stays anchored
///   to the bottom of the screen for the entire slideshow.
/// - **A game is running** → the launcher is brought to the foreground and
///   a "still there?" prompt is shown. The user can either return to the
///   game or close it; if they don't react within
///   `auto_close_countdown_secs`, the game is auto-closed.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IdleModeConfig {
    /// Seconds of inactivity before idle handling kicks in (slideshow when
    /// no game is running, "still there?" prompt while a game is running).
    /// `0` disables idle handling entirely. Default: 0.
    #[serde(default = "default_idle_timeout_secs")]
    pub idle_timeout_secs: u32,
    /// Extra seconds the very first slide stays on screen before the normal
    /// per-slide rotation kicks in. Useful to give the cabinet a moment to
    /// fade in. Default: 0.
    #[serde(default = "default_idle_start_delay_secs")]
    pub start_delay_secs: u32,
    /// Seconds each slide stays on screen before advancing to the next.
    /// Default: 30.
    #[serde(default = "default_idle_slide_duration_secs")]
    pub slide_duration_secs: u32,
    /// Constant text label rendered at the bottom of every slide (e.g.
    /// "Press any button to play"). Empty string hides the label.
    /// Default: "".
    #[serde(default)]
    pub bottom_label: String,
    /// Seconds the in-game "still there?" prompt waits for input before
    /// auto-closing the running game. Only relevant while a game is running.
    /// Default: 120.
    #[serde(default = "default_idle_auto_close_countdown_secs")]
    pub auto_close_countdown_secs: u32,
    /// Grace period in seconds after a game is launched during which the
    /// in-game idle prompt is suppressed. Prevents the auto-close from
    /// firing while a game is still on its loading / splash screens.
    /// Only affects the in-game prompt; the slideshow is unaffected because
    /// the slideshow path is gated on `!state.gameRunning` already.
    /// Default: 300.
    #[serde(default = "default_idle_post_launch_grace_secs")]
    pub post_launch_grace_secs: u32,
}

fn default_idle_timeout_secs() -> u32 {
    0
}

fn default_idle_start_delay_secs() -> u32 {
    0
}

fn default_idle_slide_duration_secs() -> u32 {
    30
}

fn default_idle_auto_close_countdown_secs() -> u32 {
    120
}

fn default_idle_post_launch_grace_secs() -> u32 {
    300
}

impl Default for IdleModeConfig {
    fn default() -> Self {
        Self {
            idle_timeout_secs: default_idle_timeout_secs(),
            start_delay_secs: default_idle_start_delay_secs(),
            slide_duration_secs: default_idle_slide_duration_secs(),
            bottom_label: String::new(),
            auto_close_countdown_secs: default_idle_auto_close_countdown_secs(),
            post_launch_grace_secs: default_idle_post_launch_grace_secs(),
        }
    }
}

/// Gamepad / controller-input tuning. The single configurable knob is
/// `deadzone`, applied to the analog stick axes in `controller.rs`. Values
/// inside ±deadzone of rest are treated as no input, which prevents
/// worn-out sticks (the kind that no longer return cleanly to centre)
/// from generating spurious nav events.
///
/// The value is also written to the analog-trigger axes if the launcher
/// ever starts using them (it currently uses the digital LB/RB shoulder
/// buttons via `Button::LeftTrigger` / `RightTrigger`, which do not pass
/// through this filter).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ControllerConfig {
    /// Stick / trigger deadzone (0.0 – 0.99). Inputs whose absolute value
    /// is below this threshold are ignored. Default: 0.2.
    #[serde(default = "default_controller_deadzone")]
    pub deadzone: f32,
}

fn default_controller_deadzone() -> f32 {
    0.2
}

impl Default for ControllerConfig {
    fn default() -> Self {
        Self {
            deadzone: default_controller_deadzone(),
        }
    }
}

/// Logging configuration. The launcher writes both to stderr (when
/// `RUST_LOG`-style filtering allows) and to a rotating-friendly log file in
/// the app data directory.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoggingConfig {
    /// Log level filter. One of `error`, `warn`, `info`, `debug`, `trace`.
    /// Can be overridden at startup via the `--log-level <LEVEL>` CLI flag or
    /// the `RUST_LOG` environment variable. Default: `info`.
    #[serde(default = "default_log_level")]
    pub level: String,
    /// Override the log file path. If `None` (default), the launcher writes
    /// to `<appDataDir>/sidequest-launcher.log`.
    #[serde(default)]
    pub file: Option<String>,
}

fn default_log_level() -> String {
    "info".to_string()
}

impl Default for LoggingConfig {
    fn default() -> Self {
        Self {
            level: default_log_level(),
            file: None,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct LauncherConfig {
    pub categories: Vec<Category>,
    pub games: Vec<Game>,
    #[serde(default)]
    pub mqtt: Option<MqttConfig>,
    #[serde(default)]
    pub runners: RunnersConfig,
    #[serde(default)]
    pub ui: UiConfig,
    #[serde(default)]
    pub logging: LoggingConfig,
    #[serde(default)]
    pub controller: ControllerConfig,
}

/// Expands a leading `~/` to the user's home directory.
pub fn expand_tilde(path: &str) -> String {
    if let Some(rest) = path.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return format!("{}/{}", home, rest);
        }
    }
    path.to_string()
}

const DEFAULT_CONFIG: &str = r#"# SideLauncher — configuration file
#
# This file lives in the app data directory. Game asset files (cover images,
# logos, screenshots, etc.) should be placed in the 'games/' subdirectory
# next to this file, organised per game:
#
#   games/
#     <game-id>/
#       cover.jpg
#       logo.png
#       bg.jpg
#       screenshot1.jpg
#
# Reference them in this file with:  game-asset://games/<game-id>/<filename>

# ---------------------------------------------------------------------------
# MQTT (optional — delete or comment out this entire section to disable)
# ---------------------------------------------------------------------------
# mqtt:
#   host: "192.168.1.100"
#   port: 1883                 # default 1883
#   username: "user"           # optional
#   password: "pass"           # optional
#   machine_id: "cab-01"       # optional, defaults to system hostname
#   topic_prefix: "gamestation" # base topic prefix; default "gamestation"
#   qos: 1                     # 0 / 1 / 2; default 1
#   discovery: false           # publish Home Assistant MQTT-Discovery messages
#   discovery_prefix: "homeassistant"  # only used if discovery: true
#   allow_system_actions: true # honour restart/reboot/shutdown commands

# ---------------------------------------------------------------------------
# Runners — global emulator / compatibility layer configuration
# All sections are optional; the values shown are the defaults.
# ---------------------------------------------------------------------------
# runners:
#
#   # Proton — run Windows games on Linux via Steam's Proton
#   proton:
#     steamRoot: ~/.steam/root          # Steam installation directory
#     version: "Proton - Experimental" # directory name under steamapps/common/
#     prefixRoot: ~/.proton             # parent dir for per-game Wine prefixes
#
#   # PCSX2 — PlayStation 2 emulator
#   pcsx2:
#     appImage: pcsx2-qt               # path to binary or AppImage
#     defaultArgs:                     # default CLI args (per-game extraArgs override these)
#       - "-bigpicture"
#       - "-fullscreen"
#
#   # DuckStation — PlayStation 1 emulator
#   duckstation:
#     appImage: duckstation-qt         # path to binary or AppImage
#     defaultArgs:                     # default CLI args (per-game extraArgs override these)
#       - "-fullscreen"

# ---------------------------------------------------------------------------
# Controller / gamepad (optional)
# ---------------------------------------------------------------------------
# controller:
#   deadzone: 0.2          # 0.0 - 0.99. Stick / trigger values within
#                          # ±deadzone of rest are treated as no input.
#                          # Crank higher (e.g. 0.35) to silence drift on
#                          # worn-out pads.

# ---------------------------------------------------------------------------
# Logging (optional)
# ---------------------------------------------------------------------------
# logging:
#   level: info                 # error / warn / info / debug / trace
#                               # also overridable via --log-level / RUST_LOG
#   file: ~/sidequest.log       # absolute path; defaults to <appDataDir>/sidequest-launcher.log

# ---------------------------------------------------------------------------
# UI feature flags (optional — all default to enabled)
# ---------------------------------------------------------------------------
# ui:
#   languages: [en, fr, de, es]  # restrict available languages (default: all)
#   allowVolumeControl: true      # show volume slider in Settings
#   allowRestart: true            # show system Restart in main Settings menu
#   allowRestartLauncher: true    # show "Restart launcher" in main Settings menu (never shown in-game)
#   allowShutdown: true           # show Shutdown option in main Settings menu
#   enableProfiles: false         # show avatar + sign-in/profile/log-out options
#   showClock: false              # show a clock in the bottom-right corner
#   launchDelaySecs: 5            # countdown before launch in seconds (0 to disable)
#   enablePlaytimeTracking: false # show per-game total playtime in the info panel
#   inGameMenu:                   # per-section toggles for the menu shown via Guide on a running game
#     showSettings: true            # show the "Settings" entry
#     showHelp: true                # show the "Help" entry
#     showAboutGame: true           # show the "About game" entry
#   notch:                        # optional branding pill anchored to the top of the screen
#     image: game-asset://logo.png  # image/logo shown in the notch (supports game-asset://)
#     text: "My Arcade"            # short text label shown in the notch
#   idleMode:                       # screensaver + in-game idle handling, both gated by idleTimeoutSecs
#     idleTimeoutSecs: 0            # seconds of inactivity before idle handling kicks in; 0 disables it entirely
#     startDelaySecs: 0             # slideshow only: extra seconds the first slide stays on screen
#     slideDurationSecs: 30         # slideshow only: seconds per slide before advancing
#     bottomLabel: ""               # slideshow only: constant text rendered at the bottom; "" hides it
#     autoCloseCountdownSecs: 120   # in-game prompt only: seconds before the game is auto-closed
#     postLaunchGraceSecs: 300      # in-game prompt only: seconds after launch during which the prompt is suppressed (loading-screen grace)
#     # When no game is running and idleTimeoutSecs elapses, a slideshow of all configured
#     # games fades in (random screenshot, logo/title, developer, year, country, players,
#     # tags and first description paragraph). Any controller or keyboard input dismisses it.
#     # When a game IS running and idleTimeoutSecs elapses with no controller input, the
#     # launcher is brought back to the foreground and a "still there?" prompt is shown
#     # with an "Auto closing in XXX..." countdown before auto-closing the game.

# ---------------------------------------------------------------------------
# Categories — add as many as you need
# ---------------------------------------------------------------------------
categories:
  - id: arcade
    label: Arcade
    sortOrder: 0
# - id: rpg
#   label: RPG
#   sortOrder: 1

# ---------------------------------------------------------------------------
# Games — remove the [] and add entries using the templates below
# ---------------------------------------------------------------------------
games: []

# ---- Steam game ----
# - id: celeste
#   title: Celeste
#   categoryId: arcade
#   developer: "Maddy Thorson & Noel Berry"
#   publisher: "Maddy Makes Games"  # optional
#   players: "1"
#   country: CA
#   releaseDate: "2018"
#   tags: [Indie, Precision Platformer, Story Rich]  # optional — plain strings, shown as pill chips
#   coverUrl: "game-asset://games/celeste/cover.jpg"
#   logoUrl: "game-asset://games/celeste/logo.png"
#   backgroundUrl: "game-asset://games/celeste/bg.jpg"
#   screenshotUrls:
#     - "game-asset://games/celeste/screenshot1.jpg"
#   trailerYoutubeId: "70d9irlxiB4"
#   qrUrl: "https://store.steampowered.com/app/504230/Celeste/"
#   launcher:
#     type: steam
#     appId: 504230
#   description:
#     - "First paragraph of the game description."
#     - "Second paragraph (optional)."
#   helpMd: |                              # optional per-game help (Markdown), surfaced in the in-game menu
#     ## Controls
#     - **A**: Jump
#     - **B**: Dash

# ---- Executable game ----
# - id: my-game
#   title: My Game
#   categoryId: arcade
#   developer: "Studio Name"
#   publisher: "Publisher Name"  # optional
#   players: "1-2"
#   country: US
#   releaseDate: "2024"
#   coverUrl: "game-asset://games/my-game/cover.jpg"
#   backgroundUrl: "game-asset://games/my-game/bg.jpg"
#   launcher:
#     type: executable
#     path: /usr/bin/my-game
#     args:
#       - "--fullscreen"
#   description:
#     - "Game description here."

# ---- Proton (Windows game via Proton) ----
# - id: my-windows-game
#   title: My Windows Game
#   categoryId: arcade
#   developer: "Studio Name"
#   publisher: "Publisher Name"  # optional
#   players: "1"
#   country: US
#   releaseDate: "2024"
#   coverUrl: "game-asset://games/my-windows-game/cover.jpg"
#   backgroundUrl: "game-asset://games/my-windows-game/bg.jpg"
#   launcher:
#     type: proton
#     exe: /media/games/MyGame/MyGame.exe
#     # prefix: /custom/prefix/path     # optional: override per-game Proton prefix
#     # extraEnv:                        # optional: extra environment variables
#     #   DXVK_HUD: "1"
#     # extraArgs: []                    # optional: args passed after the exe
#   description:
#     - "Game description here."

# ---- PCSX2 (PlayStation 2) game ----
# - id: thps4
#   title: "Tony Hawk's Pro Skater 4"
#   categoryId: arcade
#   developer: Neversoft Entertainment
#   publisher: Activision  # optional
#   players: "1-2"
#   country: US
#   releaseDate: "2002"
#   coverUrl: "game-asset://games/thps4/cover.jpg"
#   backgroundUrl: "game-asset://games/thps4/bg.jpg"
#   launcher:
#     type: pcsx2
#     isoPath: /media/games/thps4.iso
#     # extraArgs omitted → inherits runners.pcsx2.defaultArgs
#     # extraArgs:           # uncomment to override for this game only
#     #   - "-bigpicture"
#     #   - "-fullscreen"
#   description:
#     - "Game description here."

# ---- DuckStation (PlayStation 1) game ----
# - id: crash-bandicoot
#   title: Crash Bandicoot
#   categoryId: arcade
#   developer: Naughty Dog
#   publisher: Sony  # optional
#   players: "1"
#   country: US
#   releaseDate: "1996"
#   coverUrl: "game-asset://games/crash-bandicoot/cover.jpg"
#   backgroundUrl: "game-asset://games/crash-bandicoot/bg.jpg"
#   launcher:
#     type: duckstation
#     isoPath: /media/games/crash-bandicoot.bin
#     # extraArgs omitted → inherits runners.duckstation.defaultArgs
#   description:
#     - "Game description here."
"#;

/// Returns the path to config.yaml, creating a default one if needed.
///
/// In debug builds, checks the current working directory first so editing
/// the project-root config.yaml works during `tauri dev`.
pub fn ensure_config(app_data_dir: &Path) -> PathBuf {
    #[cfg(debug_assertions)]
    {
        let cwd_config = std::env::current_dir()
            .ok()
            .map(|d| d.join("config.yaml"))
            .filter(|p| p.exists());
        if let Some(path) = cwd_config {
            log::info!(
                "(dev) Using config from working directory: {}",
                path.display()
            );
            return path;
        }
    }

    let config_path = app_data_dir.join("config.yaml");
    if !config_path.exists() {
        log::info!("Creating default config at {}", config_path.display());
        if let Err(e) = std::fs::write(&config_path, DEFAULT_CONFIG) {
            log::error!("Failed to write default config: {}", e);
        }
    }
    config_path
}

pub fn load_config(path: &Path) -> Result<LauncherConfig, String> {
    let content = std::fs::read_to_string(path)
        .map_err(|e| format!("Failed to read {}: {}", path.display(), e))?;

    serde_yaml::from_str(&content).map_err(|e| format!("Failed to parse {}: {}", path.display(), e))
}

/// Lightweight, fault-tolerant peek at just the `logging.level` field from a
/// config file. Used during early launcher boot so the logger can be
/// configured before the full config is parsed (and before any errors in the
/// rest of the file would prevent boot). Returns `None` if the file is
/// missing, unreadable, or doesn't contain a `logging.level` key.
pub fn read_log_level(path: &Path) -> Option<String> {
    let content = std::fs::read_to_string(path).ok()?;
    let value: serde_yaml::Value = serde_yaml::from_str(&content).ok()?;
    let level = value.get("logging")?.get("level")?.as_str()?;
    Some(level.to_string())
}
