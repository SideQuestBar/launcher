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
#
# Launcher-wide assets (notch logo, branding) live at the appdata root and are
# referenced via the `app-asset://` scheme - e.g. drop logo.png next to this
# config file and reference it as `app-asset://logo.png`.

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
#     ca_cert: ~/certs/mqtt-ca.pem # PEM CA used to verify the broker (required)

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
#                               #   stable    -> follows github.com/Side-Quest-Bar/launcher/releases/latest
#                               #   prerelease -> follows the rolling 'rolling-prerelease' tag
#   checkDelaySecs: 30          # seconds to wait after launch before checking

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
# UI feature flags (optional - values shown are the defaults)
# ---------------------------------------------------------------------------
# ui:
#   languages: [en, fr, de]       # restrict available languages (default: all)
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
#     # When no game is running and idleTimeoutSecs elapses, a slideshow of all configured
#     # games fades in (random screenshot, logo/title, developer, year, country, players,
#     # tags and first description paragraph). Any controller or keyboard input dismisses it.
#     # When a game IS running and idleTimeoutSecs elapses with no controller input, the
#     # launcher is brought back to the foreground and a "still there?" prompt is shown
#     # with an "Auto closing in XXX..." countdown before auto-closing the game.

# ---------------------------------------------------------------------------
# Categories - add as many as you need
# ---------------------------------------------------------------------------
categories:
  - id: arcade
    label: Arcade
    sortOrder: 0
# - id: rpg
#   label: RPG
#   sortOrder: 1

# ---------------------------------------------------------------------------
# Games - remove the [] and add entries using the templates below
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
#   tags: [Indie, Precision Platformer, Story Rich]  # optional - plain strings, shown as pill chips
#   coverUrl: "game-asset://games/celeste/cover.jpg"
#   logoUrl: "game-asset://games/celeste/logo.png"
#   backgroundUrl: "game-asset://games/celeste/bg.jpg"
#   screenshotUrls:
#     - "game-asset://games/celeste/screenshot1.jpg"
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

/// Resolves which `config.yaml` the launcher reads, without creating
/// anything.
///
/// In debug builds the working directory is checked first so editing the
/// project-root config.yaml works during `tauri dev`. Both [`ensure_config`]
/// and the early-boot [`read_early_peek`] call site go through here - they
/// used to disagree, so a developer's repo-root config was ignored for the
/// early-boot settings (log level, log file, autostart args) while the rest
/// of the launcher used it.
pub fn resolve_config_path(app_data_dir: &Path) -> PathBuf {
    #[cfg(debug_assertions)]
    {
        let cwd_config = std::env::current_dir()
            .ok()
            .map(|d| d.join("config.yaml"))
            .filter(|p| p.exists());
        if let Some(path) = cwd_config {
            return path;
        }
    }
    app_data_dir.join("config.yaml")
}

/// Returns the path to config.yaml, creating a default one if needed.
/// See [`resolve_config_path`] for the lookup order.
pub fn ensure_config(app_data_dir: &Path) -> PathBuf {
    let config_path = resolve_config_path(app_data_dir);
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

/// Permission bits that let anyone other than the owner read the file.
const GROUP_OR_OTHER_READABLE: u32 = 0o044;

/// Whether a config holding `mqtt.password` is readable by other local
/// users. [`ensure_config`] creates the file `0600`, but a hand-written or
/// copied-in config gets the umask default, which is usually world-readable.
fn exposes_mqtt_password(config: &LauncherConfig, mode: u32) -> bool {
    let has_password = config
        .mqtt
        .as_ref()
        .is_some_and(|m| m.password.as_deref().is_some_and(|p| !p.is_empty()));
    has_password && mode & GROUP_OR_OTHER_READABLE != 0
}

/// Logs a warning when [`exposes_mqtt_password`] holds for the file at `path`.
pub fn warn_if_credentials_exposed(path: &Path, config: &LauncherConfig) {
    use std::os::unix::fs::PermissionsExt;
    let Ok(meta) = std::fs::metadata(path) else {
        return;
    };
    let mode = meta.permissions().mode();
    if exposes_mqtt_password(config, mode) {
        log::warn!(
            "{} contains mqtt.password but is readable by other users (mode {:03o}) - \
             run `chmod 600 {}`",
            path.display(),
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
  - id: arcade
    label: Arcade
    sortOrder: 0
games: []
"#,
        );
        let cfg = load_config(&p).expect("minimal config loads");
        assert_eq!(cfg.categories.len(), 1);
        assert_eq!(cfg.games.len(), 0);
        // Every optional section gets defaulted.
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
    fn load_config_mqtt_tls_parses_and_system_actions_default_off() {
        let dir = TempDir::new().unwrap();
        let p = write_config(
            &dir,
            r#"
categories: []
games: []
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
    fn load_config_steam_launcher_round_trip() {
        let dir = TempDir::new().unwrap();
        let p = write_config(
            &dir,
            r#"
categories:
  - id: arcade
    label: Arcade
    sortOrder: 0
games:
  - id: celeste
    title: Celeste
    developer: Maddy Makes Games
    players: "1"
    country: CA
    releaseDate: "2018"
    categoryId: arcade
    launcher:
      type: steam
      appId: 504230
    description:
      - "Solid platformer."
"#,
        );
        let cfg = load_config(&p).unwrap();
        assert_eq!(cfg.games.len(), 1);
        let g = &cfg.games[0];
        match &g.launcher {
            crate::types::Launcher::Steam { app_id } => assert_eq!(*app_id, 504230),
            other => panic!("expected Steam launcher, got {:?}", other),
        }
    }

    #[test]
    fn load_config_every_launcher_variant() {
        let dir = TempDir::new().unwrap();
        let p = write_config(
            &dir,
            r#"
categories:
  - id: arcade
    label: Arcade
    sortOrder: 0
games:
  - id: a
    title: A
    developer: Dev
    players: "1"
    country: US
    releaseDate: "2024"
    categoryId: arcade
    launcher:
      type: executable
      path: /usr/bin/foo
      args: ["--fullscreen"]
    description: ["x"]
  - id: b
    title: B
    developer: Dev
    players: "1"
    country: US
    releaseDate: "2002"
    categoryId: arcade
    launcher:
      type: pcsx2
      isoPath: /tmp/b.iso
    description: ["x"]
  - id: c
    title: C
    developer: Dev
    players: "1"
    country: US
    releaseDate: "1996"
    categoryId: arcade
    launcher:
      type: duckstation
      isoPath: /tmp/c.bin
      extraArgs: ["-fullscreen"]
    description: ["x"]
  - id: d
    title: D
    developer: Dev
    players: "1"
    country: US
    releaseDate: "2024"
    categoryId: arcade
    launcher:
      type: proton
      exe: /tmp/d.exe
      extraEnv:
        DXVK_HUD: "1"
    description: ["x"]
"#,
        );
        let cfg = load_config(&p).unwrap();
        assert_eq!(cfg.games.len(), 4);
        assert!(matches!(
            cfg.games[0].launcher,
            crate::types::Launcher::Executable { .. }
        ));
        assert!(matches!(
            cfg.games[1].launcher,
            crate::types::Launcher::Pcsx2 { .. }
        ));
        assert!(matches!(
            cfg.games[2].launcher,
            crate::types::Launcher::DuckStation { .. }
        ));
        assert!(matches!(
            cfg.games[3].launcher,
            crate::types::Launcher::Proton { .. }
        ));
    }

    #[test]
    fn load_config_rejects_unknown_launcher_type() {
        let dir = TempDir::new().unwrap();
        let p = write_config(
            &dir,
            r#"
categories:
  - id: arcade
    label: Arcade
    sortOrder: 0
games:
  - id: a
    title: A
    developer: Dev
    players: "1"
    country: US
    releaseDate: "2024"
    categoryId: arcade
    launcher:
      type: bogus
      foo: bar
    description: ["x"]
"#,
        );
        let err = load_config(&p).expect_err("unknown launcher type must fail");
        assert!(err.to_lowercase().contains("bogus") || err.to_lowercase().contains("variant"));
    }

    #[test]
    fn load_config_missing_required_field_fails() {
        let dir = TempDir::new().unwrap();
        // `games` array is required.
        let p = write_config(
            &dir,
            r#"
categories: []
"#,
        );
        assert!(load_config(&p).is_err());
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
            serde_norway::from_str("categories: []\ngames: []\nmqtt:\n  host: broker.example\n")
                .unwrap();
        cfg.mqtt.as_mut().unwrap().password = password.map(String::from);
        cfg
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
        let no_mqtt: LauncherConfig =
            serde_norway::from_str("categories: []\ngames: []\n").unwrap();
        assert!(!exposes_mqtt_password(&no_mqtt, 0o100644));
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
        let resolved = resolve_config_path(Path::new("/var/lib/app"));
        std::env::set_current_dir(prev).unwrap();
        assert_eq!(resolved, PathBuf::from("/var/lib/app/config.yaml"));
    }

    #[cfg(debug_assertions)]
    #[test]
    #[serial]
    fn resolve_config_path_prefers_working_directory_in_dev_builds() {
        // The early-boot peek and `ensure_config` must agree on this, or a
        // dev config.yaml is honoured for games but not for logging.
        let dir = TempDir::new().unwrap();
        write_config(&dir, "categories: []\ngames: []\n");
        let prev = std::env::current_dir().unwrap();
        std::env::set_current_dir(dir.path()).unwrap();
        let resolved = resolve_config_path(Path::new("/var/lib/app"));
        let expected = std::env::current_dir().unwrap().join("config.yaml");
        std::env::set_current_dir(prev).unwrap();
        assert_eq!(resolved, expected);
    }

    // ── read_early_peek (UNIT-R-19) ─────────────────────────────────────────

    #[test]
    fn read_early_peek_returns_fields_when_present() {
        let dir = TempDir::new().unwrap();
        let p = write_config(
            &dir,
            r#"
categories: []
games: []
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
    fn read_early_peek_defaults_when_fields_absent() {
        let dir = TempDir::new().unwrap();
        let p = write_config(&dir, "categories: []\ngames: []\n");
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
games: []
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
    fn updater_config_rejects_unknown_channel() {
        let dir = TempDir::new().unwrap();
        let p = write_config(
            &dir,
            r#"
categories: []
games: []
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
        let p = write_config(&dir, "categories: []\ngames: []\n");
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
games: []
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
