// SPDX-License-Identifier: GPL-3.0-or-later
//! Config loading and small path utilities.
//!
//! The serde structs themselves live in [`types`]; this module owns the
//! runtime entry points: the bundled default YAML written on first run, the
//! `~/`-expansion helper used by every launcher path, and the early-boot
//! [`read_early_peek`] snapshot that lets `logging.rs` and the autostart
//! plugin configure themselves before the full config has been parsed.

mod types;

pub use types::*;

use std::path::{Path, PathBuf};

/// Expands a leading `~/` to the user's home directory.
///
/// Used on every config path that might be home-relative - Proton's
/// `steam_root`, the emulator AppImage paths, the optional `logging.file`
/// override, etc. Only handles the leading `~/` form; `~user/` is returned
/// verbatim because the launcher has no need for it and matching `~user`
/// would require shelling out to `getpwnam`.
pub fn expand_tilde(path: &str) -> String {
    if let Some(rest) = path.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return format!("{}/{}", home, rest);
        }
    }
    path.to_string()
}

const DEFAULT_CONFIG: &str = r#"# SideLauncher - configuration file
#
# This file holds the launcher-wide settings only. Games are NOT listed here:
# each game is a package folder under 'games/' next to this file, named after
# the game's id:
#
#   games/
#     celeste/
#       manifest.yaml        title, developer, launch options, ...
#       cover.jpg            images are picked up automatically by name
#       background.jpg
#       screenshots/1.jpg
#       launch/1.jpg
#       help.md
#
# The package format is documented in docs/game-packages.md. A game shows up
# in the carousel once its id is listed in at least one category below.
#
# Launcher-wide assets (notch logo, branding) live at the appdata root and are
# referenced via the `app-asset://` scheme - e.g. drop logo.png next to this
# config file and reference it as `app-asset://logo.png`.

# ---------------------------------------------------------------------------
# Categories - the carousel tabs, in display order
# ---------------------------------------------------------------------------
# Each category has a label and the ids (folder names) of its games, in
# carousel order. A game can be listed in several categories. `id` is
# optional (defaults to a slug of the label) and is what the MQTT
# `lock_category` action refers to. With no categories at all, every
# installed game is shown under a single "All games" tab.
categories: []
# - label: Platformers
#   games: [celeste, hollow-knight]
# - id: party
#   label: Party games
#   games: [overcooked2, towerfall, celeste]

# ---------------------------------------------------------------------------
# MQTT (optional - delete or comment out this entire section to disable)
# ---------------------------------------------------------------------------
# mqtt:
#   host: "192.168.1.100"
#   port: 1883                 # default 1883
#   username: "user"           # optional
#   password: "pass"           # optional; keep this file private (chmod 600)
#   machine_id: "cab-01"       # optional, defaults to system hostname
#   topic_prefix: "gamestation" # base topic prefix; default "gamestation"
#   qos: 1                     # 0 / 1 / 2; default 1
#   discovery: false           # publish Home Assistant MQTT-Discovery messages
#   discovery_prefix: "homeassistant"  # only used if discovery: true
#   allow_system_actions: false # honour restart/reboot/shutdown commands (opt-in!)
#   tls:                       # optional; remember to switch port (usually 8883)
#     enabled: false
#     ca_cert: ~/certs/mqtt-ca.pem # optional, PEM CA used to verify the broker;
#                                  # without it, the CAs the system trusts

# ---------------------------------------------------------------------------
# Runners - global emulator / compatibility layer configuration
# All sections are optional; the values shown are the defaults.
# ---------------------------------------------------------------------------
# runners:
#
#   # Proton - run Windows games on Linux via Steam's Proton
#   proton:
#     steamRoot: ~/.steam/root          # Steam installation directory
#     version: "Proton - Experimental" # directory name under steamapps/common/
#     prefixRoot: ~/.proton             # parent dir for per-game Wine prefixes
#
#   # PCSX2 - PlayStation 2 emulator
#   pcsx2:
#     appImage: pcsx2-qt               # path to binary or AppImage
#     defaultArgs:                     # default CLI args (per-game extraArgs override these)
#       - "-bigpicture"
#       - "-fullscreen"
#
#   # DuckStation - PlayStation 1 emulator
#   duckstation:
#     appImage: duckstation-qt         # path to binary or AppImage
#     defaultArgs:                     # default CLI args (per-game extraArgs override these)
#       - "-batch"
#       - "-fullscreen"

# ---------------------------------------------------------------------------
# Controller / gamepad (optional)
# ---------------------------------------------------------------------------
# controller:
#   deadzone: 0.2          # 0.0 - 0.99. Left-stick values within ±deadzone
#                          # of rest are treated as no input. Crank higher
#                          # (e.g. 0.35) to silence drift on worn-out pads.
#   vibration: true        # rumble pulse on carousel/menu navigation

# ---------------------------------------------------------------------------
# Logging (optional)
# ---------------------------------------------------------------------------
# logging:
#   level: info                 # error / warn / info / debug / trace
#                               # also overridable via --log-level / RUST_LOG /
#                               # SIDELAUNCHER_LOG_LEVEL
#   file: ~/sidequest.log       # absolute path; a per-launch -YYYYMMDD-HHMMSS
#                               # suffix is appended to the stem. Defaults to
#                               # <appDataDir>/sidequest-launcher-<timestamp>.log
#   retentionDays: 7            # prune launcher logs older than this on boot
#
# Both backend (Rust) and frontend (SolidJS) logs land in the same file via
# tauri-plugin-log. Frontend log lines are tagged with `webview` in the
# `target` field so they're easy to grep.

# ---------------------------------------------------------------------------
# Auto-updater (optional)
# ---------------------------------------------------------------------------
# Auto-updates are off by default. The updater runs in both dev and release
# builds; `enabled` is the only gate.
# updater:
#   enabled: false              # set true to check for updates on boot
#   channel: stable             # "stable" (default) or "prerelease"
#                               #   stable    -> follows github.com/SideQuestBar/launcher/releases/latest
#                               #   prerelease -> follows the rolling 'rolling-prerelease' tag
#   checkDelaySecs: 30          # seconds to wait after launch before checking

# ---------------------------------------------------------------------------
# System updates (optional)
# ---------------------------------------------------------------------------
# Updates of the operating system (CachyOS / Arch, Fedora, Debian / Ubuntu).
# Installing them needs scripts/system-updates.sh set up once on the machine.
# systemUpdates:
#   mode: off                   # "off", "notify" (only count) or "auto"
#   days: [mon, tue, wed, thu, fri, sat, sun]  # auto: when a window starts
#   from: "04:00"               # auto: the window, in local time
#   to: "07:00"
#   checkIntervalHours: 6

# ---------------------------------------------------------------------------
# Autostart (optional)
# ---------------------------------------------------------------------------
# Off by default. Flipping `enabled` to true registers an XDG .desktop entry
# under ~/.config/autostart/ on the next launcher start; flipping it back to
# false removes the entry. Args are appended to the Exec= line.
# autostart:
#   enabled: false
#   args: []                    # e.g. ["--log-level=info"]

# ---------------------------------------------------------------------------
# Remote management (optional - off by default)
# ---------------------------------------------------------------------------
# SideQuest-only: connects the cabinet to the SideQuest Launcher Web
# platform, which is not open source. Its setup is documented with the
# platform, not here. Leave this section out - with it absent or
# `enabled: false` the launcher makes no network calls for it and writes none
# of its files.
# remote:
#   enabled: false
#   player:                       # player sign-in by QR code: favourites,
#     enabled: false              # screenshots and cloud memory cards

# ---------------------------------------------------------------------------
# UI (optional - values shown are the defaults)
# ---------------------------------------------------------------------------
# ui:
#   language: en                  # UI language: en, de or fr. There is no
#                                 # language switcher in the launcher - pick the
#                                 # language your game content is written in.
#   allowVolumeControl: true      # show volume slider in Settings
#   allowRestart: true            # show system Restart in main Settings menu
#   allowRestartLauncher: true    # show "Restart launcher" in main Settings menu (never shown in-game)
#   allowShutdown: true           # show Shutdown option in main Settings menu
#   enableProfiles: false         # reserved for a future profiles feature (no-op today)
#   showClock: false              # show a clock in the bottom-right corner
#   timeFormat: "24h"             # clock format when showClock is true: "24h" (default) or "12h"
#   uiScale: 1.0                  # global UI scale multiplier (clamped 0.5–2.0); lower = smaller
#   launchDelaySecs: 5            # countdown before launch in seconds (0 to disable)
#   enablePlaytimeTracking: false # show per-game total playtime in the info panel
#   inGameMenu:                   # per-section toggles for the menu shown via Guide on a running game
#     showSettings: true            # show the "Settings" entry
#     showHelp: true                # show the "Help" entry
#     showAboutGame: true           # show the "About game" entry
#   notch:                        # optional branding pill anchored to the top of the screen
#     image: app-asset://logo.png # image shown in the notch. `app-asset://` resolves
#                                 # under the appdata root (logo.png lives alongside
#                                 # config.yaml). `game-asset://` and https:// also work.
#     text: "My Arcade"           # short text label shown in the notch
#   idleMode:                       # screensaver + in-game idle handling, both gated by idleTimeoutSecs
#     idleTimeoutSecs: 0            # seconds of inactivity before idle handling kicks in; 0 disables it entirely
#     startDelaySecs: 0             # slideshow only: extra seconds the first slide stays on screen
#     slideDurationSecs: 30         # slideshow only: seconds per slide before advancing
#     bottomLabel: ""               # slideshow only: constant text rendered at the bottom; "" hides it
#     autoCloseCountdownSecs: 120   # in-game prompt only: seconds before the game is auto-closed
#     postLaunchGraceSecs: 300      # in-game prompt only: seconds after launch during which the prompt is suppressed (loading-screen grace)
#     # When no game is running and idleTimeoutSecs elapses, a slideshow of all categorised
#     # games fades in (random screenshot, logo/title, developer, year, country, players,
#     # tags and first description paragraph). Any controller or keyboard input dismisses it.
#     # When a game IS running and idleTimeoutSecs elapses with no controller input, the
#     # launcher is brought back to the foreground and a "still there?" prompt is shown
#     # with an "Auto closing in XXX..." countdown before auto-closing the game.
"#;

/// Resolves which `config.yaml` the launcher reads, without creating
/// anything.
///
/// In debug builds the working directory is checked first, so that a
/// `config.yaml` in the project root works during `tauri dev` (with the games in
/// `games/` next to it, see [`games_dir`]). `tauri dev` starts the launcher in
/// `src-tauri/`, so from there its parent is checked too. Both [`ensure_config`]
/// and the early-boot [`read_early_peek`] call site go through here - they
/// used to disagree, so a developer's repo-root config was ignored for the
/// early-boot settings (log level, log file, autostart args) while the rest
/// of the launcher used it.
///
/// `explicit` is the `--config` flag and wins over everything else. A
/// relative path is anchored to the working directory once, here, because
/// the games directory is derived from the config's parent.
pub fn resolve_config_path(app_data_dir: &Path, explicit: Option<&Path>) -> PathBuf {
    if let Some(path) = explicit {
        return std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    }
    #[cfg(debug_assertions)]
    {
        let cwd = std::env::current_dir().ok();
        let root = cwd
            .as_deref()
            .filter(|d| d.ends_with("src-tauri"))
            .and_then(Path::parent);
        let dev_config = [cwd.as_deref(), root]
            .into_iter()
            .flatten()
            .map(|d| d.join("config.yaml"))
            .find(|p| p.exists());
        if let Some(path) = dev_config {
            return path;
        }
    }
    app_data_dir.join("config.yaml")
}

/// Returns the path to config.yaml, creating a default one if needed.
/// See [`resolve_config_path`] for the lookup order. A `--config` file is
/// never created: a mistyped path must fail the load rather than boot the
/// cabinet on defaults.
pub fn ensure_config(app_data_dir: &Path, explicit: Option<&Path>) -> PathBuf {
    let config_path = resolve_config_path(app_data_dir, explicit);
    if explicit.is_some() {
        return config_path;
    }
    #[cfg(debug_assertions)]
    if config_path.parent() != Some(app_data_dir) {
        log::info!(
            "(dev) Using config from working directory: {}",
            config_path.display()
        );
        return config_path;
    }

    if !config_path.exists() {
        log::info!("Creating default config at {}", config_path.display());
        // 0600: the config may later hold MQTT credentials, so don't leave
        // it readable by other local users.
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&config_path)
        {
            Ok(mut f) => {
                if let Err(e) = f.write_all(DEFAULT_CONFIG.as_bytes()) {
                    log::error!("Failed to write default config: {}", e);
                }
            }
            Err(e) => log::error!("Failed to create default config: {}", e),
        }
    }
    config_path
}

/// Read and parse `config.yaml` into a [`LauncherConfig`]. Returns a
/// human-readable error string on failure so the caller can log it.
pub fn load_config(path: &Path) -> Result<LauncherConfig, String> {
    let content = std::fs::read_to_string(path)
        .map_err(|e| format!("Failed to read {}: {}", path.display(), e))?;

    serde_norway::from_str(&content)
        .map_err(|e| format!("Failed to parse {}: {}", path.display(), e))
}

/// Directory holding the game packages: `games/` next to the config file
/// that was actually loaded, so the dev-build `./config.yaml` pairs with a
/// `./games/` in the same working directory.
pub fn games_dir(config_path: &Path) -> PathBuf {
    config_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("games")
}

/// Permission bits that let anyone other than the owner read the file.
const GROUP_OR_OTHER_READABLE: u32 = 0o044;

/// The secrets `config` holds, by config key. A `remote.token` counts even
/// while `remote.enabled` is false - it is still a live credential.
fn secrets_in(config: &LauncherConfig) -> Vec<&'static str> {
    let mut out = Vec::new();
    if config
        .mqtt
        .as_ref()
        .is_some_and(|m| m.password.as_deref().is_some_and(|p| !p.is_empty()))
    {
        out.push("mqtt.password");
    }
    if !config.remote.token.trim().is_empty() {
        out.push("remote.token");
    }
    out
}

/// The secrets in a config that is readable by other local users.
/// [`ensure_config`] creates the file `0600`, but a hand-written or copied-in
/// config gets the umask default, which is usually world-readable.
fn exposed_secrets(config: &LauncherConfig, mode: u32) -> Vec<&'static str> {
    if mode & GROUP_OR_OTHER_READABLE == 0 {
        return Vec::new();
    }
    secrets_in(config)
}

/// Logs a warning when [`exposed_secrets`] finds anything for the file at
/// `path`.
pub fn warn_if_credentials_exposed(path: &Path, config: &LauncherConfig) {
    use std::os::unix::fs::PermissionsExt;
    let Ok(meta) = std::fs::metadata(path) else {
        return;
    };
    let mode = meta.permissions().mode();
    let exposed = exposed_secrets(config, mode);
    if !exposed.is_empty() {
        log::warn!(
            "{} contains {} but is readable by other users (mode {:03o}) - \
             run `chmod 600 {}`",
            path.display(),
            exposed.join(" and "),
            mode & 0o777,
            path.display()
        );
    }
}

/// Fault-tolerant early-boot snapshot of the handful of config fields needed
/// before the full config can be parsed: the logger must be configured
/// before `load_config` gets a chance to surface YAML errors, and the
/// autostart plugin registers its `Exec=` args before `setup()` runs.
///
/// One file read and one YAML parse for all of them - these used to be four
/// separate peek functions, each re-reading and re-parsing the same file.
/// Every field falls back to its default when the file is missing,
/// unreadable, or malformed.
#[derive(Debug, Default, PartialEq)]
pub struct EarlyPeek {
    /// `logging.level`; `None` means use the compiled-in default.
    pub log_level: Option<String>,
    /// `logging.file` override, verbatim (tilde expansion is the caller's
    /// responsibility).
    pub log_file: Option<String>,
    /// `logging.retentionDays`; the caller substitutes the default (7).
    pub log_retention_days: Option<u32>,
    /// `autostart.args` baked into the XDG autostart `Exec=` line.
    pub autostart_args: Vec<String>,
    /// `ui.softwareRendering`: must be known before the webview is created.
    pub software_rendering: bool,
}

pub fn read_early_peek(path: &Path) -> EarlyPeek {
    let Ok(content) = std::fs::read_to_string(path) else {
        return EarlyPeek::default();
    };
    let Ok(value) = serde_norway::from_str::<serde_norway::Value>(&content) else {
        return EarlyPeek::default();
    };

    let logging = value.get("logging");
    let logging_str = |key: &str| {
        logging
            .and_then(|l| l.get(key))
            .and_then(|v| v.as_str())
            .map(String::from)
    };
    EarlyPeek {
        log_level: logging_str("level"),
        log_file: logging_str("file"),
        log_retention_days: logging
            .and_then(|l| l.get("retentionDays"))
            .and_then(|v| v.as_u64())
            .and_then(|d| u32::try_from(d).ok()),
        autostart_args: value
            .get("autostart")
            .and_then(|a| a.get("args"))
            .and_then(|a| a.as_sequence())
            .map(|seq| {
                seq.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default(),
        software_rendering: value
            .get("ui")
            .and_then(|u| u.get("softwareRendering"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
    }
}

/// Returns the early-boot app data directory for the launcher identifier.
/// Computed without Tauri (which can only resolve this *inside* `setup()`,
/// too late for plugin registration) by following XDG conventions:
/// `$XDG_DATA_HOME/<id>` if set, else `$HOME/.local/share/<id>`.
pub fn early_app_data_dir() -> Option<PathBuf> {
    const IDENTIFIER: &str = "bar.side-quest.launcher";
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        if !xdg.is_empty() {
            return Some(PathBuf::from(xdg).join(IDENTIFIER));
        }
    }
    let home = std::env::var("HOME").ok()?;
    Some(PathBuf::from(home).join(".local/share").join(IDENTIFIER))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serial_test::serial;
    use std::io::Write;
    use tempfile::TempDir;

    // ── expand_tilde (UNIT-R-01) ────────────────────────────────────────────

    #[test]
    #[serial]
    fn expand_tilde_replaces_leading_tilde_slash() {
        std::env::set_var("HOME", "/home/test");
        assert_eq!(expand_tilde("~/foo"), "/home/test/foo");
        assert_eq!(expand_tilde("~/"), "/home/test/");
    }

    #[test]
    #[serial]
    fn expand_tilde_passes_through_paths_without_tilde() {
        std::env::set_var("HOME", "/home/test");
        assert_eq!(expand_tilde("/etc/hosts"), "/etc/hosts");
        assert_eq!(expand_tilde("relative/path"), "relative/path");
        assert_eq!(expand_tilde(""), "");
    }

    #[test]
    #[serial]
    fn expand_tilde_leaves_user_form_alone() {
        // Per the doc-comment, `~user/foo` is not supported - only `~/`.
        std::env::set_var("HOME", "/home/test");
        assert_eq!(expand_tilde("~other/foo"), "~other/foo");
    }

    #[test]
    #[serial]
    fn expand_tilde_falls_through_when_home_unset() {
        std::env::remove_var("HOME");
        assert_eq!(expand_tilde("~/foo"), "~/foo");
    }

    // ── load_config (UNIT-R-02 / R-03) ──────────────────────────────────────

    fn write_config(dir: &TempDir, yaml: &str) -> std::path::PathBuf {
        let p = dir.path().join("config.yaml");
        let mut f = std::fs::File::create(&p).unwrap();
        f.write_all(yaml.as_bytes()).unwrap();
        p
    }

    #[test]
    fn load_config_minimal_succeeds() {
        let dir = TempDir::new().unwrap();
        let p = write_config(
            &dir,
            r#"
categories:
  - label: Arcade
    games: [celeste]
"#,
        );
        let cfg = load_config(&p).expect("minimal config loads");
        assert_eq!(cfg.categories.len(), 1);
        assert_eq!(cfg.categories[0].id, None);
        assert_eq!(cfg.categories[0].games, vec!["celeste"]);
        // Every optional section gets defaulted.
        assert_eq!(cfg.ui.language, "en");
        assert_eq!(cfg.runners.pcsx2.app_image, "pcsx2-qt");
        assert_eq!(
            cfg.runners.pcsx2.default_args,
            vec!["-bigpicture", "-fullscreen"]
        );
        assert_eq!(
            cfg.runners.duckstation.default_args,
            vec!["-batch", "-fullscreen"]
        );
        assert_eq!(cfg.runners.proton.version, "Proton - Experimental");
        assert!(cfg.ui.allow_volume_control);
        assert!(cfg.ui.allow_restart);
        assert!(cfg.ui.allow_restart_launcher);
        assert!(cfg.ui.allow_shutdown);
        assert_eq!(cfg.ui.launch_delay_secs, 5);
        assert_eq!(cfg.ui.ui_scale, 1.0);
        assert!(cfg.ui.in_game_menu.show_settings);
        assert!(cfg.ui.in_game_menu.show_help);
        assert!(cfg.ui.in_game_menu.show_about_game);
        assert!(cfg.controller.vibration);
        assert!((cfg.controller.deadzone - 0.2).abs() < f32::EPSILON);
        assert_eq!(cfg.ui.idle_mode.idle_timeout_secs, 0);
        assert_eq!(cfg.ui.idle_mode.slide_duration_secs, 30);
        assert_eq!(cfg.ui.idle_mode.auto_close_countdown_secs, 120);
        assert_eq!(cfg.ui.idle_mode.post_launch_grace_secs, 300);
    }

    #[test]
    fn load_config_empty_file_sections_all_default() {
        let dir = TempDir::new().unwrap();
        let p = write_config(
            &dir,
            "ui:
  language: de
",
        );
        let cfg = load_config(&p).expect("categories are optional");
        assert!(cfg.categories.is_empty());
        assert_eq!(cfg.ui.language, "de");
    }

    #[test]
    fn load_config_category_with_explicit_id() {
        let dir = TempDir::new().unwrap();
        let p = write_config(
            &dir,
            "categories:\n  - id: ps2\n    label: PlayStation 2\n    games: [thps4, gta3]\n",
        );
        let cfg = load_config(&p).unwrap();
        assert_eq!(cfg.categories[0].id.as_deref(), Some("ps2"));
        assert_eq!(cfg.categories[0].games, vec!["thps4", "gta3"]);
    }

    #[test]
    fn load_config_mqtt_tls_parses_and_system_actions_default_off() {
        let dir = TempDir::new().unwrap();
        let p = write_config(
            &dir,
            r#"
categories: []
mqtt:
  host: "127.0.0.1"
  tls:
    enabled: true
    ca_cert: /etc/mosquitto/ca.pem
"#,
        );
        let cfg = load_config(&p).expect("mqtt tls config loads");
        let mqtt = cfg.mqtt.expect("mqtt section present");
        // Remote shutdown/reboot over MQTT is strictly opt-in.
        assert!(!mqtt.allow_system_actions);
        let tls = mqtt.tls.expect("tls section present");
        assert!(tls.enabled);
        assert_eq!(tls.ca_cert.as_deref(), Some("/etc/mosquitto/ca.pem"));
    }

    #[test]
    fn load_config_category_without_label_fails() {
        let dir = TempDir::new().unwrap();
        let p = write_config(&dir, "categories:\n  - id: arcade\n    games: []\n");
        assert!(load_config(&p).is_err());
    }

    #[test]
    fn games_dir_sits_next_to_the_config_file() {
        assert_eq!(
            games_dir(Path::new("/var/lib/app/config.yaml")),
            PathBuf::from("/var/lib/app/games")
        );
    }

    #[test]
    fn load_config_missing_file_fails() {
        let dir = TempDir::new().unwrap();
        let p = dir.path().join("does-not-exist.yaml");
        let err = load_config(&p).expect_err("missing file must fail");
        assert!(err.contains("Failed to read"));
    }

    // ── credential exposure (SEC-16) ────────────────────────────────────────

    fn config_with_mqtt_password(password: Option<&str>) -> LauncherConfig {
        let mut cfg: LauncherConfig =
            serde_norway::from_str("categories: []\nmqtt:\n  host: broker.example\n").unwrap();
        cfg.mqtt.as_mut().unwrap().password = password.map(String::from);
        cfg
    }

    fn exposes_mqtt_password(cfg: &LauncherConfig, mode: u32) -> bool {
        exposed_secrets(cfg, mode).contains(&"mqtt.password")
    }

    #[test]
    fn exposes_mqtt_password_flags_group_or_world_readable_files() {
        let cfg = config_with_mqtt_password(Some("hunter2"));
        assert!(exposes_mqtt_password(&cfg, 0o100644));
        assert!(exposes_mqtt_password(&cfg, 0o100640));
        assert!(exposes_mqtt_password(&cfg, 0o100604));
        assert!(!exposes_mqtt_password(&cfg, 0o100600));
    }

    #[test]
    fn exposes_mqtt_password_ignores_configs_without_a_password() {
        assert!(!exposes_mqtt_password(
            &config_with_mqtt_password(None),
            0o100644
        ));
        assert!(!exposes_mqtt_password(
            &config_with_mqtt_password(Some("")),
            0o100644
        ));
        let no_mqtt: LauncherConfig = serde_norway::from_str("categories: []\n").unwrap();
        assert!(!exposes_mqtt_password(&no_mqtt, 0o100644));
    }

    // SEC-16b: the remote station token is a credential too.
    #[test]
    fn exposed_secrets_flags_a_readable_remote_token() {
        let cfg: LauncherConfig = serde_norway::from_str(
            "remote:\n  enabled: true\n  url: https://x\n  token: sls_abc\n",
        )
        .unwrap();
        assert_eq!(exposed_secrets(&cfg, 0o100644), vec!["remote.token"]);
        assert!(exposed_secrets(&cfg, 0o100600).is_empty());

        let mut both = config_with_mqtt_password(Some("hunter2"));
        both.remote.token = "sls_abc".into();
        assert_eq!(
            exposed_secrets(&both, 0o100640),
            vec!["mqtt.password", "remote.token"]
        );
    }

    #[test]
    fn remote_config_debug_output_redacts_the_token() {
        let cfg: LauncherConfig =
            serde_norway::from_str("remote:\n  token: sls_supersecret\n").unwrap();
        let rendered = format!("{cfg:?}");
        assert!(!rendered.contains("sls_supersecret"), "{rendered}");
        assert!(rendered.contains("<redacted>"), "{rendered}");
    }

    // ── remote config ───────────────────────────────────────────────────────

    #[test]
    fn remote_config_defaults_to_disabled_when_absent() {
        let dir = TempDir::new().unwrap();
        let p = write_config(&dir, "categories: []\n");
        let cfg = load_config(&p).unwrap();
        assert!(!cfg.remote.enabled);
        assert!(cfg.remote.url.is_empty());
        assert!(cfg.remote.token.is_empty());
        assert_eq!(cfg.remote.sync_interval_mins, 15);
        assert_eq!(cfg.remote.ca_cert, None);
    }

    #[test]
    fn remote_config_parses_full_block() {
        let dir = TempDir::new().unwrap();
        let p = write_config(
            &dir,
            r#"
remote:
  enabled: true
  url: "https://launcher.example.com"
  token: "sls_abc"
  syncIntervalMins: 0
  caCert: ~/certs/ca.pem
"#,
        );
        let cfg = load_config(&p).unwrap();
        assert!(cfg.remote.enabled);
        assert_eq!(cfg.remote.url, "https://launcher.example.com");
        assert_eq!(cfg.remote.token, "sls_abc");
        assert_eq!(cfg.remote.sync_interval_mins, 0);
        assert_eq!(cfg.remote.ca_cert.as_deref(), Some("~/certs/ca.pem"));
    }

    #[test]
    fn remote_config_partial_block_keeps_defaults() {
        let dir = TempDir::new().unwrap();
        let p = write_config(&dir, "remote:\n  enabled: false\n");
        let cfg = load_config(&p).unwrap();
        assert!(!cfg.remote.enabled);
        assert_eq!(cfg.remote.sync_interval_mins, 15);
    }

    #[test]
    fn player_config_defaults_to_off_with_sensible_values() {
        let dir = TempDir::new().unwrap();
        let p = write_config(&dir, "remote:\n  enabled: true\n");
        let cfg = load_config(&p).unwrap();
        let player = &cfg.remote.player;
        assert!(!player.enabled);
        assert!(!cfg.remote.players_enabled());
        assert_eq!(player.idle_sign_out_secs, 300);
        assert!(player.share_button);
        assert!(player.cloud_saves);
        assert_eq!(player.screenshot_command[0], "spectacle");
        assert!(player.screenshot_command.iter().any(|a| a == "{file}"));
        assert_eq!(
            cfg.runners.pcsx2.settings_ini,
            "~/.config/PCSX2/inis/PCSX2.ini"
        );
        assert_eq!(
            cfg.runners.duckstation.settings_ini,
            "~/.local/share/duckstation/settings.ini"
        );
    }

    #[test]
    fn player_config_parses_and_needs_remote_enabled() {
        let dir = TempDir::new().unwrap();
        let p = write_config(
            &dir,
            r#"
remote:
  enabled: false
  player:
    enabled: true
    idleSignOutSecs: 0
    screenshotCommand: [grim, "{file}"]
    shareButton: false
    cloudSaves: false
runners:
  pcsx2:
    settingsIni: /tmp/PCSX2.ini
  duckstation:
    settingsIni: /tmp/settings.ini
"#,
        );
        let cfg = load_config(&p).unwrap();
        let player = &cfg.remote.player;
        assert!(player.enabled);
        assert!(!cfg.remote.players_enabled(), "remote itself is off");
        assert_eq!(player.idle_sign_out_secs, 0);
        assert_eq!(player.screenshot_command, ["grim", "{file}"]);
        assert!(!player.share_button);
        assert!(!player.cloud_saves);
        assert_eq!(cfg.runners.pcsx2.settings_ini, "/tmp/PCSX2.ini");
        assert_eq!(cfg.runners.duckstation.settings_ini, "/tmp/settings.ini");
    }

    #[test]
    fn default_config_template_parses_with_remote_disabled() {
        let cfg: LauncherConfig = serde_norway::from_str(DEFAULT_CONFIG).unwrap();
        assert!(!cfg.remote.enabled);
    }

    #[test]
    fn mqtt_config_debug_output_redacts_the_password() {
        let cfg = config_with_mqtt_password(Some("hunter2"));
        let rendered = format!("{cfg:?}");
        assert!(!rendered.contains("hunter2"), "{rendered}");
        assert!(rendered.contains("<redacted>"), "{rendered}");
    }

    // ── resolve_config_path ─────────────────────────────────────────────────

    #[test]
    #[serial]
    fn resolve_config_path_uses_app_data_dir_without_a_cwd_config() {
        let dir = TempDir::new().unwrap();
        let prev = std::env::current_dir().unwrap();
        // An empty temp dir as CWD: no ./config.yaml to prefer.
        std::env::set_current_dir(dir.path()).unwrap();
        let resolved = resolve_config_path(Path::new("/var/lib/app"), None);
        std::env::set_current_dir(prev).unwrap();
        assert_eq!(resolved, PathBuf::from("/var/lib/app/config.yaml"));
    }

    #[test]
    #[serial]
    fn resolve_config_path_prefers_the_explicit_path() {
        // A ./config.yaml in the CWD must not win over `--config`, in dev
        // builds either.
        let dir = TempDir::new().unwrap();
        write_config(&dir, "categories: []\n");
        let prev = std::env::current_dir().unwrap();
        std::env::set_current_dir(dir.path()).unwrap();
        let absolute = resolve_config_path(
            Path::new("/var/lib/app"),
            Some(Path::new("/etc/launcher/station.yaml")),
        );
        let relative = resolve_config_path(
            Path::new("/var/lib/app"),
            Some(Path::new("cfg/station.yaml")),
        );
        let expected = std::env::current_dir().unwrap().join("cfg/station.yaml");
        std::env::set_current_dir(prev).unwrap();
        assert_eq!(absolute, PathBuf::from("/etc/launcher/station.yaml"));
        assert_eq!(relative, expected);
    }

    #[cfg(debug_assertions)]
    #[test]
    #[serial]
    fn resolve_config_path_prefers_working_directory_in_dev_builds() {
        // The early-boot peek and `ensure_config` must agree on this, or a
        // dev config.yaml is honoured for games but not for logging.
        let dir = TempDir::new().unwrap();
        write_config(&dir, "categories: []\n");
        let prev = std::env::current_dir().unwrap();
        std::env::set_current_dir(dir.path()).unwrap();
        let resolved = resolve_config_path(Path::new("/var/lib/app"), None);
        let expected = std::env::current_dir().unwrap().join("config.yaml");
        std::env::set_current_dir(prev).unwrap();
        assert_eq!(resolved, expected);
    }

    // `tauri dev` runs the launcher in src-tauri/: the config.yaml in the
    // project root was never read.
    #[cfg(debug_assertions)]
    #[test]
    #[serial]
    fn resolve_config_path_finds_the_project_root_config_during_tauri_dev() {
        let dir = TempDir::new().unwrap();
        write_config(&dir, "categories: []\n");
        let prev = std::env::current_dir().unwrap();
        let from = |sub: &str| {
            let cwd = dir.path().join(sub);
            std::fs::create_dir_all(&cwd).unwrap();
            std::env::set_current_dir(&cwd).unwrap();
            resolve_config_path(Path::new("/var/lib/app"), None)
        };
        let (dev, elsewhere) = (from("src-tauri"), from("other"));
        std::env::set_current_dir(prev).unwrap();
        assert_eq!(
            dev.canonicalize().unwrap(),
            dir.path().join("config.yaml").canonicalize().unwrap()
        );
        assert_eq!(elsewhere, PathBuf::from("/var/lib/app/config.yaml"));
    }

    // ── read_early_peek (UNIT-R-19) ─────────────────────────────────────────

    #[test]
    fn read_early_peek_returns_fields_when_present() {
        let dir = TempDir::new().unwrap();
        let p = write_config(
            &dir,
            r#"
categories: []
logging:
  level: debug
  file: ~/sidequest.log
  retentionDays: 14
"#,
        );
        let peek = read_early_peek(&p);
        assert_eq!(peek.log_level, Some("debug".into()));
        assert_eq!(peek.log_file, Some("~/sidequest.log".into()));
        assert_eq!(peek.log_retention_days, Some(14));
        assert!(peek.autostart_args.is_empty());
    }

    #[test]
    fn read_early_peek_software_rendering_is_opt_in() {
        let dir = TempDir::new().unwrap();
        let p = write_config(&dir, "categories: []\nui:\n  softwareRendering: true\n");
        assert!(read_early_peek(&p).software_rendering);
        assert!(load_config(&p).unwrap().ui.software_rendering);

        let p = write_config(&dir, "categories: []\nui:\n  uiScale: 1.2\n");
        assert!(!read_early_peek(&p).software_rendering);
        assert!(!load_config(&p).unwrap().ui.software_rendering);
    }

    #[test]
    fn read_early_peek_defaults_when_fields_absent() {
        let dir = TempDir::new().unwrap();
        let p = write_config(&dir, "categories: []\n");
        assert_eq!(read_early_peek(&p), EarlyPeek::default());
    }

    #[test]
    fn read_early_peek_defaults_on_malformed_yaml_without_panic() {
        let dir = TempDir::new().unwrap();
        let p = dir.path().join("c.yaml");
        std::fs::write(&p, "{not: valid: yaml [").unwrap();
        // Must not panic; just yields the defaults.
        assert_eq!(read_early_peek(&p), EarlyPeek::default());
    }

    #[test]
    fn read_early_peek_defaults_when_file_missing() {
        let p = std::path::Path::new("/nonexistent/sidelauncher-config.yaml");
        assert_eq!(read_early_peek(p), EarlyPeek::default());
    }

    // ── default values (UNIT-R-03 - InGameMenuConfig, TimeFormat, etc.) ────

    #[test]
    fn time_format_round_trip() {
        let cfg: TimeFormat = serde_norway::from_str("24h").unwrap();
        assert_eq!(cfg, TimeFormat::H24);
        let cfg: TimeFormat = serde_norway::from_str("12h").unwrap();
        assert_eq!(cfg, TimeFormat::H12);
        // Capitalised alias.
        let cfg: TimeFormat = serde_norway::from_str("12H").unwrap();
        assert_eq!(cfg, TimeFormat::H12);
    }

    #[test]
    fn in_game_menu_config_defaults() {
        let c = InGameMenuConfig::default();
        assert!(c.show_settings);
        assert!(c.show_help);
        assert!(c.show_about_game);
    }

    #[test]
    fn controller_config_default_has_vibration_on() {
        let c = ControllerConfig::default();
        assert!(c.vibration);
        assert!((c.deadzone - 0.2).abs() < f32::EPSILON);
    }

    // ── updater config (new in this release) ─────────────────────────────────

    #[test]
    fn updater_config_default_is_disabled_on_stable() {
        let c = UpdaterConfig::default();
        assert!(!c.enabled);
        assert_eq!(c.channel, UpdateChannel::Stable);
        assert_eq!(c.check_delay_secs, 30);
    }

    #[test]
    fn updater_config_parses_full_block() {
        let dir = TempDir::new().unwrap();
        let p = write_config(
            &dir,
            r#"
categories: []
updater:
  enabled: true
  channel: prerelease
  checkDelaySecs: 5
"#,
        );
        let cfg = load_config(&p).unwrap();
        assert!(cfg.updater.enabled);
        assert_eq!(cfg.updater.channel, UpdateChannel::Prerelease);
        assert_eq!(cfg.updater.check_delay_secs, 5);
    }

    #[test]
    fn system_updates_are_off_unless_configured() {
        let dir = TempDir::new().unwrap();
        let cfg = load_config(&write_config(&dir, "categories: []\n")).unwrap();
        assert_eq!(cfg.system_updates, SystemUpdatesConfig::default());
        assert_eq!(cfg.system_updates.mode, SystemUpdateMode::Off);
        assert_eq!(cfg.system_updates.days.len(), 7);
    }

    #[test]
    fn system_updates_parse_and_round_trip() {
        let dir = TempDir::new().unwrap();
        // Unquoted times too.
        let p = write_config(
            &dir,
            "systemUpdates:\n  mode: auto\n  days: [mon, fri]\n  from: 23:30\n  to: \"05:00\"\n  checkIntervalHours: 12\n",
        );
        let updates = load_config(&p).unwrap().system_updates;
        assert_eq!(updates.mode, SystemUpdateMode::Auto);
        assert_eq!(updates.days, [Day::Mon, Day::Fri]);
        assert_eq!(updates.check_interval_hours, 12);
        let json = serde_json::to_value(&updates).unwrap();
        assert_eq!(json["from"], "23:30");
        assert_eq!(json["to"], "05:00");
        assert_eq!(json["mode"], "auto");
    }

    #[test]
    fn system_updates_reject_a_time_that_is_none() {
        let dir = TempDir::new().unwrap();
        let p = write_config(&dir, "systemUpdates:\n  from: \"25:00\"\n");
        assert!(load_config(&p).is_err());
    }

    #[test]
    fn updater_config_rejects_unknown_channel() {
        let dir = TempDir::new().unwrap();
        let p = write_config(
            &dir,
            r#"
categories: []
updater:
  enabled: true
  channel: nightly
"#,
        );
        assert!(load_config(&p).is_err());
    }

    #[test]
    fn updater_config_loads_when_block_absent() {
        // Existing installs without an `updater:` section in their config
        // must still load - auto-update is opt-in.
        let dir = TempDir::new().unwrap();
        let p = write_config(&dir, "categories: []\n");
        let cfg = load_config(&p).unwrap();
        assert!(!cfg.updater.enabled);
        assert_eq!(cfg.updater.channel, UpdateChannel::Stable);
    }

    // ── autostart config (new in this release) ───────────────────────────────

    #[test]
    fn autostart_config_default_is_disabled() {
        let c = AutostartConfig::default();
        assert!(!c.enabled);
        assert!(c.args.is_empty());
    }

    #[test]
    fn autostart_config_parses_full_block() {
        let dir = TempDir::new().unwrap();
        let p = write_config(
            &dir,
            r#"
categories: []
autostart:
  enabled: true
  args: ["--log-level=info", "--foo"]
"#,
        );
        let cfg = load_config(&p).unwrap();
        assert!(cfg.autostart.enabled);
        assert_eq!(cfg.autostart.args, vec!["--log-level=info", "--foo"]);
    }

    #[test]
    fn read_early_peek_returns_autostart_args_without_full_parse() {
        // The peek is used at plugin-init time, BEFORE load_config gets a
        // chance to surface YAML errors elsewhere in the file. Even when
        // mandatory sections are missing, the args must come back when
        // their own subtree is valid YAML.
        let dir = TempDir::new().unwrap();
        let p = write_config(
            &dir,
            r#"
autostart:
  args: ["--foo", "--bar"]
"#,
        );
        assert_eq!(read_early_peek(&p).autostart_args, vec!["--foo", "--bar"]);
    }

    // ── early_app_data_dir ──────────────────────────────────────────────────

    #[test]
    #[serial]
    fn early_app_data_dir_uses_xdg_data_home_when_set() {
        std::env::set_var("XDG_DATA_HOME", "/tmp/custom-xdg");
        let p = early_app_data_dir().unwrap();
        assert_eq!(p, PathBuf::from("/tmp/custom-xdg/bar.side-quest.launcher"));
        std::env::remove_var("XDG_DATA_HOME");
    }

    #[test]
    #[serial]
    fn early_app_data_dir_falls_back_to_local_share() {
        std::env::remove_var("XDG_DATA_HOME");
        std::env::set_var("HOME", "/home/cabinet");
        let p = early_app_data_dir().unwrap();
        assert_eq!(
            p,
            PathBuf::from("/home/cabinet/.local/share/bar.side-quest.launcher")
        );
    }

    #[test]
    #[serial]
    fn early_app_data_dir_returns_none_when_no_env() {
        std::env::remove_var("XDG_DATA_HOME");
        std::env::remove_var("HOME");
        assert!(early_app_data_dir().is_none());
        // Reset HOME so subsequent tests don't observe an unset value.
        std::env::set_var("HOME", "/home/test");
    }
}
