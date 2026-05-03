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
}

fn default_mqtt_port() -> u16 {
    1883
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
    /// Show the Restart option in the menu. Default: true.
    #[serde(default = "default_true")]
    pub allow_restart: bool,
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
    /// Optional kiosk-style idle video playlist. See `IdleModeConfig`.
    #[serde(default)]
    pub idle_mode: IdleModeConfig,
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
            allow_shutdown: true,
            enable_profiles: false,
            show_clock: false,
            launch_delay_secs: default_launch_delay_secs(),
            enable_playtime_tracking: false,
            idle_mode: IdleModeConfig::default(),
            notch: None,
        }
    }
}

/// Idle-mode (screensaver) configuration. When enabled and no input has been
/// received for `timeout_secs`, a full-screen video player loops the playlist.
/// Each entry is a plain URL — YouTube links (youtube.com / youtu.be) are
/// auto-detected on the frontend and rendered via the YouTube IFrame API;
/// every other URL (HTTP, https, game-asset://) is played through Video.JS.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IdleModeConfig {
    #[serde(default = "default_false")]
    pub enabled: bool,
    #[serde(default = "default_idle_timeout_secs")]
    pub timeout_secs: u32,
    #[serde(default)]
    pub playlist: Vec<String>,
}

fn default_idle_timeout_secs() -> u32 {
    120
}

impl Default for IdleModeConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            timeout_secs: default_idle_timeout_secs(),
            playlist: Vec::new(),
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
#   port: 1883             # default 1883
#   username: "user"       # optional
#   password: "pass"       # optional
#   machine_id: "cab-01"   # optional, defaults to hostname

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
# UI feature flags (optional — all default to enabled)
# ---------------------------------------------------------------------------
# ui:
#   languages: [en, fr, de, es]  # restrict available languages (default: all)
#   allowVolumeControl: true      # show volume slider in Settings
#   allowRestart: true            # show Restart option in menu
#   allowShutdown: true           # show Shutdown option in menu
#   enableProfiles: false         # show avatar + sign-in/profile/log-out options
#   showClock: false              # show a clock in the bottom-right corner
#   launchDelaySecs: 5            # countdown before launch in seconds (0 to disable)
#   enablePlaytimeTracking: false # show per-game total playtime in the info panel
#   notch:                        # optional branding pill anchored to the top of the screen
#     image: game-asset://logo.png  # image/logo shown in the notch (supports game-asset://)
#     text: "My Arcade"            # short text label shown in the notch
#   idleMode:                     # screensaver-style idle video playlist
#     enabled: false              # set true to fade in a video after `timeoutSecs` of inactivity
#     timeoutSecs: 120            # idle threshold in seconds
#     playlist:                   # any input dismisses the overlay; the player loops
#       - https://www.youtube.com/watch?v=dQw4w9WgXcQ   # YouTube auto-detected from the URL
#       - https://example.com/clip.mp4                  # HTTP video file
#       - game-asset://idle/clip.mp4                    # local file under games/idle/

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
