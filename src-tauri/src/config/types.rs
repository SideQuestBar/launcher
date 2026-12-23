// SPDX-License-Identifier: GPL-3.0-or-later
//! Serde-deserializable config structs and their `Default` impls.
//!
//! Every field that comes from `config.yaml` is defined here; the surrounding
//! `mod.rs` owns the `load_config` / `ensure_config` plumbing and the bundled
//! `DEFAULT_CONFIG` template that's written on first run. Games are not part
//! of this file - each one is a `games/<id>/` package, see [`crate::games`].
//!
//! Adding a new field?
//! 1. Add it to the matching struct here (with `#[serde(default = "...")]` or
//!    a `Default` impl if it's optional).
//! 2. Document it in `config.yaml.example` *and* in `docs/configuration.md`.
//! 3. Mirror the type in `src/types/index.ts` if the frontend reads it via
//!    `get_ui_config` or any other Tauri command.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Serialize, Deserialize)]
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
    /// received over MQTT should be honoured. Default: `false` - anyone who
    /// can publish to the broker could otherwise power the machine off, so
    /// remote system control is strictly opt-in.
    #[serde(default)]
    pub allow_system_actions: bool,
    /// TLS settings for the broker connection. Plain TCP when omitted.
    #[serde(default)]
    pub tls: Option<MqttTlsConfig>,
}

/// Hand-written so the broker password can't reach a log file through a
/// stray `{:?}` on this struct or on [`LauncherConfig`].
impl std::fmt::Debug for MqttConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MqttConfig")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "<redacted>"))
            .field("machine_id", &self.machine_id)
            .field("topic_prefix", &self.topic_prefix)
            .field("qos", &self.qos)
            .field("discovery", &self.discovery)
            .field("discovery_prefix", &self.discovery_prefix)
            .field("allow_system_actions", &self.allow_system_actions)
            .field("tls", &self.tls)
            .finish()
    }
}

/// TLS settings for the MQTT broker connection.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MqttTlsConfig {
    /// Enable TLS. Default: `false`. Remember to also switch `port` (TLS
    /// brokers conventionally listen on 8883, not 1883).
    #[serde(default)]
    pub enabled: bool,
    /// Path to a PEM CA certificate (or bundle) used to verify the broker,
    /// e.g. the self-signed CA of a local Mosquitto. `~` is expanded. Without
    /// it, the broker is verified with the CAs the system trusts. When neither
    /// can be read, MQTT stays off rather than falling back to plain TCP.
    pub ca_cert: Option<String>,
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
    #[serde(default = "default_pcsx2_args")]
    pub default_args: Vec<String>,
    /// PCSX2's settings file; its `[Folders] MemoryCards` is pointed at a
    /// preset's or a player's cards for such launches. `~` is expanded.
    #[serde(default = "default_pcsx2_settings_ini")]
    pub settings_ini: String,
}

fn default_pcsx2_app_image() -> String {
    "pcsx2-qt".into()
}

fn default_pcsx2_args() -> Vec<String> {
    vec!["-bigpicture".into(), "-fullscreen".into()]
}

fn default_pcsx2_settings_ini() -> String {
    "~/.config/PCSX2/inis/PCSX2.ini".into()
}

impl Default for Pcsx2Config {
    fn default() -> Self {
        Self {
            app_image: default_pcsx2_app_image(),
            default_args: default_pcsx2_args(),
            settings_ini: default_pcsx2_settings_ini(),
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
    #[serde(default = "default_duckstation_args")]
    pub default_args: Vec<String>,
    /// DuckStation's settings file (`[MemoryCards] Directory`). `~` is expanded.
    #[serde(default = "default_duckstation_settings_ini")]
    pub settings_ini: String,
}

fn default_duckstation_app_image() -> String {
    "duckstation-qt".into()
}

fn default_duckstation_args() -> Vec<String> {
    vec!["-batch".into(), "-fullscreen".into()]
}

fn default_duckstation_settings_ini() -> String {
    "~/.local/share/duckstation/settings.ini".into()
}

impl Default for DuckStationConfig {
    fn default() -> Self {
        Self {
            app_image: default_duckstation_app_image(),
            default_args: default_duckstation_args(),
            settings_ini: default_duckstation_settings_ini(),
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

fn default_language() -> String {
    "en".to_string()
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
/// Exit Game are always shown - the rest are launcher- and game-feature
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
    /// UI language code (`en`, `de` or `fr`). There is no in-launcher
    /// language switcher: the game content is written in one language, so
    /// the chrome around it is pinned to match. Unknown codes fall back to
    /// English on the frontend. Default: `en`.
    #[serde(default = "default_language")]
    pub language: String,
    /// Show the volume control in Settings. Default: true.
    #[serde(default = "default_true")]
    pub allow_volume_control: bool,
    /// Show the Restart option (system reboot) in the main menu. Default: true.
    #[serde(default = "default_true")]
    pub allow_restart: bool,
    /// Show the "Restart launcher" option in the **main** Settings menu.
    /// This is intentionally never shown in the in-game menu - it's a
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
    /// Clock display format. One of `"24h"` (default) or `"12h"`. Only
    /// affects the clock when `show_clock` is true.
    #[serde(default = "default_time_format")]
    pub time_format: TimeFormat,
    /// UI scale multiplier applied to the root font-size (and thus every
    /// `rem`-based dimension). 1.0 is the default; 0.85 makes everything
    /// ~15% smaller, 1.2 makes it ~20% larger. Clamped to 0.5–2.0 at runtime.
    #[serde(default = "default_ui_scale")]
    pub ui_scale: f32,
    /// Seconds to count down before launching a game. 0 disables the countdown. Default: 5.
    #[serde(default = "default_launch_delay_secs")]
    pub launch_delay_secs: u32,
    /// Show per-game playtime totals in the info panel. Persistence always happens; this only toggles the UI. Default: false.
    #[serde(default = "default_false")]
    pub enable_playtime_tracking: bool,
    /// Draw the launcher on the CPU instead of the GPU
    /// (`WEBKIT_DISABLE_DMABUF_RENDERER=1`). Only for a machine whose GPU
    /// driver leaves the launcher window blank: animations stutter in this
    /// mode. Read before the webview exists (`read_early_peek`). Default: false.
    #[serde(default = "default_false")]
    pub software_rendering: bool,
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
            language: default_language(),
            allow_volume_control: true,
            allow_restart: true,
            allow_restart_launcher: true,
            allow_shutdown: true,
            enable_profiles: false,
            in_game_menu: InGameMenuConfig::default(),
            show_clock: false,
            time_format: default_time_format(),
            ui_scale: default_ui_scale(),
            launch_delay_secs: default_launch_delay_secs(),
            enable_playtime_tracking: false,
            software_rendering: false,
            idle_mode: IdleModeConfig::default(),
            notch: None,
        }
    }
}

/// Clock display format. `H24` renders e.g. `14:05`; `H12` renders e.g.
/// `2:05 PM` (locale-driven AM/PM marker).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TimeFormat {
    #[serde(rename = "24h", alias = "24H")]
    H24,
    #[serde(rename = "12h", alias = "12H")]
    H12,
}

fn default_time_format() -> TimeFormat {
    TimeFormat::H24
}

fn default_ui_scale() -> f32 {
    1.0
}

/// Idle-mode configuration. When `idle_timeout_secs > 0` and no input has
/// been received for that many seconds, two distinct things can happen:
///
/// - **No game running** → a full-screen slideshow of the configured games
///   fades in. Each slide picks a random screenshot (games without
///   screenshots are skipped) and overlays the game's logo or title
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

/// Gamepad / controller-input tuning. Two knobs: `deadzone` for stick
/// drift filtering, and `vibration` for the small haptic feedback pulse
/// fired on every navigation event. Both can be overridden at runtime -
/// the deadzone via a config-edit-and-restart, the vibration via the
/// Settings menu (which calls `set_vibration_enabled` and persists the
/// choice in localStorage).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ControllerConfig {
    /// Stick / trigger deadzone (0.0 – 0.99). Inputs whose absolute value
    /// is below this threshold are ignored - prevents worn-out sticks
    /// (the kind that no longer return cleanly to centre) from generating
    /// spurious nav events. Default: 0.2.
    #[serde(default = "default_controller_deadzone")]
    pub deadzone: f32,
    /// Whether the controller vibrates briefly on every navigation event
    /// (`nav_*`, `lb`, `rb`). Set the default for fresh installs here;
    /// users can flip it at runtime in the Settings menu and that choice
    /// persists across launches via localStorage. Default: true.
    #[serde(default = "default_true")]
    pub vibration: bool,
}

fn default_controller_deadzone() -> f32 {
    0.2
}

impl Default for ControllerConfig {
    fn default() -> Self {
        Self {
            deadzone: default_controller_deadzone(),
            vibration: true,
        }
    }
}

/// Logging configuration. The launcher writes one timestamped log file per
/// launch under the app data directory (alongside stderr) and prunes files
/// older than [`Self::retention_days`] on startup.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoggingConfig {
    /// Log level filter. One of `error`, `warn`, `info`, `debug`, `trace`.
    /// Can be overridden at startup via the `--log-level <LEVEL>` CLI flag or
    /// the `RUST_LOG` environment variable. Default: `info`.
    #[serde(default = "default_log_level")]
    pub level: String,
    /// Override the log file path. The launcher creates one log file per
    /// launch, appending a timestamp to the basename you supply - e.g.
    /// `~/sidequest.log` becomes `~/sidequest-20260522-194523.log`. If
    /// `None` (default), files land under
    /// `<appDataDir>/sidequest-launcher-<timestamp>.log`.
    #[serde(default)]
    pub file: Option<String>,
    /// Maximum age, in days, of historical log files. On every launch the
    /// log directory is scanned and any matching log file with an mtime
    /// older than this is deleted. Set to `0` to keep logs forever.
    /// Default: `7`.
    #[serde(default = "default_log_retention_days")]
    pub retention_days: u32,
}

fn default_log_level() -> String {
    "info".to_string()
}

fn default_log_retention_days() -> u32 {
    7
}

impl Default for LoggingConfig {
    fn default() -> Self {
        Self {
            level: default_log_level(),
            file: None,
            retention_days: default_log_retention_days(),
        }
    }
}

/// Auto-update channel. `Stable` follows GitHub's "latest" release alias;
/// `Prerelease` follows the rolling pre-release tag the master CI publishes
/// on every push to `master`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateChannel {
    Stable,
    Prerelease,
}

fn default_update_channel() -> UpdateChannel {
    UpdateChannel::Stable
}

fn default_update_check_delay_secs() -> u32 {
    30
}

/// Auto-updater configuration. The updater runs in both dev and release
/// builds; the only gate is the `enabled` flag below.
///
/// Auto-update is opt-in: an arcade cabinet operator probably doesn't want
/// the launcher fetching a new binary mid-event, so `enabled` defaults to
/// `false`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdaterConfig {
    /// Whether to check for and apply updates automatically on launch.
    /// Default: `false`.
    #[serde(default = "default_false")]
    pub enabled: bool,
    /// Which channel to follow: `stable` (default) or `prerelease`.
    /// Stable follows the `vX.Y.Z` release tags; prerelease follows the
    /// fixed `rolling-prerelease` tag that the master CI re-points on
    /// every push (the per-commit `prerelease-<sha>` releases are archives,
    /// not an update channel).
    #[serde(default = "default_update_channel")]
    pub channel: UpdateChannel,
    /// Seconds to wait after launcher start before the first automatic
    /// update check. Gives the boot path room to finish painting the
    /// carousel first. Default: 30.
    #[serde(default = "default_update_check_delay_secs")]
    pub check_delay_secs: u32,
}

impl Default for UpdaterConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            channel: default_update_channel(),
            check_delay_secs: default_update_check_delay_secs(),
        }
    }
}

/// Autostart configuration - launches SideLauncher on user login via the
/// XDG autostart entry the plugin manages (writes a `.desktop` file under
/// `~/.config/autostart/`).
///
/// Off by default: fresh installs don't surprise users by registering an
/// autostart entry without consent. Flipping `enabled` to `true` registers
/// the entry on the next launcher start; flipping it back to `false`
/// unregisters it. The launcher reconciles the on-disk state with the
/// config value on every boot.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutostartConfig {
    /// Whether the launcher should start on user login. Default: `false`.
    #[serde(default = "default_false")]
    pub enabled: bool,
    /// Extra arguments appended to the autostart entry's `Exec=` line.
    /// Useful for forcing a specific log level on cabinet boots, e.g.
    /// `["--log-level=info"]`. Default: empty.
    #[serde(default)]
    pub args: Vec<String>,
}

/// When and how the operating system's own updates are installed
/// ([`crate::system_updates`]). Off by default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SystemUpdateMode {
    /// Never looks for updates.
    #[default]
    Off,
    /// Counts the pending updates; installs them only when asked to.
    Notify,
    /// Also installs them by itself, inside the time window.
    Auto,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Day {
    Mon,
    Tue,
    Wed,
    Thu,
    Fri,
    Sat,
    Sun,
}

impl From<chrono::Weekday> for Day {
    fn from(day: chrono::Weekday) -> Self {
        match day {
            chrono::Weekday::Mon => Self::Mon,
            chrono::Weekday::Tue => Self::Tue,
            chrono::Weekday::Wed => Self::Wed,
            chrono::Weekday::Thu => Self::Thu,
            chrono::Weekday::Fri => Self::Fri,
            chrono::Weekday::Sat => Self::Sat,
            chrono::Weekday::Sun => Self::Sun,
        }
    }
}

/// A local time of day, `HH:MM`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct TimeOfDay(pub chrono::NaiveTime);

impl TryFrom<String> for TimeOfDay {
    type Error = String;
    fn try_from(text: String) -> Result<Self, Self::Error> {
        chrono::NaiveTime::parse_from_str(text.trim(), "%H:%M")
            .map(Self)
            .map_err(|_| format!("'{text}' is not a time of day (HH:MM)"))
    }
}

impl From<TimeOfDay> for String {
    fn from(time: TimeOfDay) -> Self {
        time.0.format("%H:%M").to_string()
    }
}

/// `systemUpdates`: updates of the operating system (pacman, dnf, apt).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemUpdatesConfig {
    #[serde(default)]
    pub mode: SystemUpdateMode,
    /// `auto`: the days a window starts on. Default: every day.
    #[serde(default = "default_update_days")]
    pub days: Vec<Day>,
    /// `auto`: start of the window, local time. Default: `04:00`.
    #[serde(default = "default_update_from")]
    pub from: TimeOfDay,
    /// `auto`: end of the window; before `from` means the next morning.
    /// Default: `07:00`.
    #[serde(default = "default_update_to")]
    pub to: TimeOfDay,
    /// Hours between checks. At least 1. Default: 6.
    #[serde(default = "default_update_check_hours")]
    pub check_interval_hours: u32,
}

fn default_update_days() -> Vec<Day> {
    use Day::*;
    vec![Mon, Tue, Wed, Thu, Fri, Sat, Sun]
}

fn hour(hour: u32) -> TimeOfDay {
    TimeOfDay(chrono::NaiveTime::from_hms_opt(hour, 0, 0).unwrap_or_default())
}

fn default_update_from() -> TimeOfDay {
    hour(4)
}

fn default_update_to() -> TimeOfDay {
    hour(7)
}

fn default_update_check_hours() -> u32 {
    6
}

impl Default for SystemUpdatesConfig {
    fn default() -> Self {
        Self {
            mode: SystemUpdateMode::Off,
            days: default_update_days(),
            from: default_update_from(),
            to: default_update_to(),
            check_interval_hours: default_update_check_hours(),
        }
    }
}

fn default_sync_interval_mins() -> u32 {
    15
}

fn default_metrics_interval_secs() -> u32 {
    30
}

/// Opt-in remote management by a SideQuest Launcher Web platform: the
/// platform deploys game packages and categories to this station, and the
/// station reports its status and game sessions back. SideQuest-only: the
/// platform is not open source, and the setup guide (`docs/launcher-setup.md`)
/// lives in its repository.
///
/// Off by default. With `enabled: false` (or the section absent) the launcher
/// makes no network calls for it and writes none of its files.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteConfig {
    /// Whether remote management is active. Default: `false`.
    #[serde(default = "default_false")]
    pub enabled: bool,
    /// Base URL of the web platform, e.g. `https://launcher.example.com`.
    #[serde(default)]
    pub url: String,
    /// Station token issued by the web platform. Sent as a bearer token; never
    /// logged.
    #[serde(default)]
    pub token: String,
    /// Minutes between background syncs. `0` syncs only at boot and on MQTT
    /// `cmd/sync`. Default: 15.
    #[serde(default = "default_sync_interval_mins")]
    pub sync_interval_mins: u32,
    /// Optional extra PEM CA certificate (or bundle) trusted for the platform's
    /// TLS certificate, in addition to the system trust store. `~` is expanded.
    #[serde(default)]
    pub ca_cert: Option<String>,
    /// Seconds between system stats reports (CPU, memory, disks,
    /// temperatures, GPU, network). `0` turns them off; at least 10.
    /// Default: 30.
    #[serde(default = "default_metrics_interval_secs")]
    pub metrics_interval_secs: u32,
    /// Player sign-in by QR code and what hangs off it (favourites,
    /// screenshots, cloud memory cards). Needs `enabled` too.
    #[serde(default)]
    pub player: PlayerConfig,
}

impl Default for RemoteConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            url: String::new(),
            token: String::new(),
            sync_interval_mins: default_sync_interval_mins(),
            ca_cert: None,
            metrics_interval_secs: default_metrics_interval_secs(),
            player: PlayerConfig::default(),
        }
    }
}

impl RemoteConfig {
    /// Whether the player features are active: remote management and the
    /// player section both enabled.
    pub fn players_enabled(&self) -> bool {
        self.enabled && self.player.enabled
    }
}

/// `remote.player`: players sign in on the station with their account on the
/// web platform. Off by default.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerConfig {
    #[serde(default = "default_false")]
    pub enabled: bool,
    /// Seconds without controller input, while no game is running, after
    /// which the player is signed out. `0` disables the timer (the slideshow
    /// and the in-game idle auto-close still sign out). Default: 300.
    #[serde(default = "default_idle_sign_out_secs")]
    pub idle_sign_out_secs: u32,
    /// Screenshot command; `{file}` is replaced by the output path (a `.jpg`).
    /// Default: Spectacle in background mode.
    #[serde(default = "default_screenshot_command")]
    pub screenshot_command: Vec<String>,
    /// Read the Share button of Xbox controllers (xpadneo) as the screenshot
    /// button. Default: true.
    #[serde(default = "default_true")]
    pub share_button: bool,
    /// Personal memory-card slots in the games with a `personal-save`
    /// launch option; without it those options are hidden. Default: true.
    #[serde(default = "default_true")]
    pub cloud_saves: bool,
}

fn default_idle_sign_out_secs() -> u32 {
    300
}

fn default_screenshot_command() -> Vec<String> {
    [
        "spectacle",
        "--background",
        "--nonotify",
        "--fullscreen",
        "--output",
        "{file}",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}

impl Default for PlayerConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            idle_sign_out_secs: default_idle_sign_out_secs(),
            screenshot_command: default_screenshot_command(),
            share_button: true,
            cloud_saves: true,
        }
    }
}

/// Hand-written so the station token can't reach a log file through a stray
/// `{:?}` on this struct or on [`LauncherConfig`].
impl std::fmt::Debug for RemoteConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteConfig")
            .field("enabled", &self.enabled)
            .field("url", &self.url)
            .field(
                "token",
                &if self.token.is_empty() {
                    ""
                } else {
                    "<redacted>"
                },
            )
            .field("sync_interval_mins", &self.sync_interval_mins)
            .field("ca_cert", &self.ca_cert)
            .field("metrics_interval_secs", &self.metrics_interval_secs)
            .field("player", &self.player)
            .finish()
    }
}

/// A carousel tab. Games are referenced by their package folder name; a game
/// may be listed in several categories, and the list order is the carousel
/// order.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryConfig {
    /// Stable identifier used by MQTT (`lock_category`). Defaults to a slug
    /// of `label` (`"Retro Classics"` → `retro-classics`).
    #[serde(default)]
    pub id: Option<String>,
    pub label: String,
    #[serde(default)]
    pub games: Vec<String>,
    /// Game id → the launch options this tab shows for it, in the order
    /// given: by their `id` in the game's manifest, or by their 1-based
    /// position in it. A game without an entry shows all of its options.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub launch_options: BTreeMap<String, Vec<LaunchOptionRef>>,
    /// From remote management: the same options by position, for a game whose
    /// manifest has no ids (a package from before them).
    #[serde(skip)]
    pub launch_option_numbers: BTreeMap<String, Vec<usize>>,
}

/// One launch option of a category's `launchOptions`: its manifest `id`
/// (stays when options move) or its 1-based position.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum LaunchOptionRef {
    Number(usize),
    Id(String),
}

impl std::fmt::Display for LaunchOptionRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LaunchOptionRef::Number(n) => write!(f, "{n}"),
            LaunchOptionRef::Id(id) => f.write_str(id),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct LauncherConfig {
    /// Carousel tabs, in display order. When empty, every installed game is
    /// shown under a single implicit "All games" tab.
    #[serde(default)]
    pub categories: Vec<CategoryConfig>,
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
    #[serde(default)]
    pub updater: UpdaterConfig,
    #[serde(default)]
    pub autostart: AutostartConfig,
    #[serde(default, rename = "systemUpdates")]
    pub system_updates: SystemUpdatesConfig,
    #[serde(default)]
    pub remote: RemoteConfig,
}
