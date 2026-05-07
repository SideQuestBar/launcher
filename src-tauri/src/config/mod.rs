// SPDX-License-Identifier: GPL-3.0-or-later
//! Config loading and small path utilities.
//!
//! The serde structs themselves live in [`types`]; this module owns the
//! runtime entry points: the bundled default YAML written on first run, the
//! `~/`-expansion helper used by every launcher path, and the early-boot
//! `read_log_level` peek that lets `logging.rs` configure the logger before
//! the full config has been parsed.

mod types;

pub use types::*;

use std::path::{Path, PathBuf};

/// Expands a leading `~/` to the user's home directory.
///
/// Used on every config path that might be home-relative — Proton's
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
#
# Launcher-wide assets (notch logo, branding) live at the appdata root and are
# referenced via the `app-asset://` scheme — e.g. drop logo.png next to this
# config file and reference it as `app-asset://logo.png`.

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

/// Read and parse `config.yaml` into a [`LauncherConfig`]. Returns a
/// human-readable error string on failure so the caller can log it.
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
