// SPDX-License-Identifier: GPL-3.0-or-later
//! Integration tests for the full config loader, including tilde expansion
//! interactions across HOME-relative paths and the default-application
//! behaviour for omitted sections.

use serial_test::serial;
use sidequest_launcher_lib::config::{
    ensure_config, expand_tilde, load_config, read_early_peek, resolve_config_path,
};
use std::io::Write;
use tempfile::TempDir;

/// Runs `f` with the process CWD pointed at `dir`, restoring it afterwards.
/// The dev-build config lookup is CWD-relative, so these tests have to own
/// it - hence `#[serial]` on every caller.
fn with_cwd<T>(dir: &TempDir, f: impl FnOnce() -> T) -> T {
    let prev = std::env::current_dir().unwrap();
    std::env::set_current_dir(dir.path()).unwrap();
    let out = f();
    std::env::set_current_dir(prev).unwrap();
    out
}

fn write_config(dir: &TempDir, yaml: &str) -> std::path::PathBuf {
    let p = dir.path().join("config.yaml");
    let mut f = std::fs::File::create(&p).unwrap();
    f.write_all(yaml.as_bytes()).unwrap();
    p
}

#[test]
fn rich_config_round_trips_with_defaults_applied() {
    // BOOT-30 / UNIT-R-03: every default-able section omitted must produce
    // a fully-populated runtime config.
    let dir = TempDir::new().unwrap();
    let p = write_config(
        &dir,
        r#"
categories:
  - id: arcade
    label: Arcade
    sortOrder: 0
  - id: rpg
    label: RPG
    sortOrder: 1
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
      - "Tight precision platformer."
"#,
    );
    let cfg = load_config(&p).unwrap();
    assert_eq!(cfg.categories.len(), 2);
    assert_eq!(cfg.games.len(), 1);

    // Defaults preserved
    assert_eq!(cfg.runners.proton.steam_root, "~/.steam/root");
    assert_eq!(cfg.runners.proton.version, "Proton - Experimental");
    assert_eq!(cfg.runners.pcsx2.app_image, "pcsx2-qt");
    assert_eq!(
        cfg.runners.pcsx2.default_args,
        vec!["-bigpicture", "-fullscreen"]
    );
    assert!(cfg.ui.allow_volume_control);
    assert!(cfg.ui.allow_restart_launcher);
    assert!(cfg.ui.in_game_menu.show_help);
    assert!(cfg.controller.vibration);
}

#[test]
#[serial]
fn early_peek_reads_the_same_file_ensure_config_returns() {
    // Regression: the early-boot peek used to hard-code
    // `<appDataDir>/config.yaml` while `ensure_config` could resolve
    // somewhere else, so logging / autostart settings came from a different
    // file than the rest of the launcher's configuration.
    let appdata = TempDir::new().unwrap();
    std::fs::write(
        appdata.path().join("config.yaml"),
        "categories: []\ngames: []\nlogging:\n  level: debug\nautostart:\n  args: [\"--foo\"]\n",
    )
    .unwrap();

    let neutral_cwd = TempDir::new().unwrap();
    let (ensured, early) = with_cwd(&neutral_cwd, || {
        (
            ensure_config(appdata.path()),
            resolve_config_path(appdata.path()),
        )
    });

    assert_eq!(ensured, early);
    assert_eq!(ensured, appdata.path().join("config.yaml"));
    let peek = read_early_peek(&early);
    assert_eq!(peek.log_level.as_deref(), Some("debug"));
    assert_eq!(peek.autostart_args, vec!["--foo"]);
}

#[cfg(debug_assertions)]
#[test]
#[serial]
fn dev_build_early_peek_follows_the_working_directory_config() {
    // The documented dev quirk: `./config.yaml` wins in debug builds. It has
    // to win for the early-boot settings too, or a developer's log level is
    // silently taken from a stale appdata file.
    let appdata = TempDir::new().unwrap();
    std::fs::write(
        appdata.path().join("config.yaml"),
        "categories: []\ngames: []\nlogging:\n  level: error\n",
    )
    .unwrap();

    let cwd = TempDir::new().unwrap();
    std::fs::write(
        cwd.path().join("config.yaml"),
        "categories: []\ngames: []\nlogging:\n  level: trace\n",
    )
    .unwrap();

    let peek = with_cwd(&cwd, || {
        let path = resolve_config_path(appdata.path());
        assert_eq!(path, ensure_config(appdata.path()));
        read_early_peek(&path)
    });
    assert_eq!(peek.log_level.as_deref(), Some("trace"));
}

#[test]
fn tilde_expansion_handles_proton_paths() {
    // BOOT-04: ~ in `runners.proton.steamRoot` / `prefixRoot` must expand.
    let saved_home = std::env::var("HOME").ok();
    std::env::set_var("HOME", "/home/cabinet");

    assert_eq!(expand_tilde("~/.steam/root"), "/home/cabinet/.steam/root");
    assert_eq!(expand_tilde("~/.proton"), "/home/cabinet/.proton");

    if let Some(h) = saved_home {
        std::env::set_var("HOME", h);
    } else {
        std::env::remove_var("HOME");
    }
}

#[test]
fn config_with_partial_in_game_menu_only_overrides_specified_fields() {
    // BOOT-32 / RT-21: showSettings:false must leave showHelp and
    // showAboutGame at their defaults.
    let dir = TempDir::new().unwrap();
    let p = write_config(
        &dir,
        r#"
categories:
  - id: arcade
    label: Arcade
    sortOrder: 0
games: []
ui:
  inGameMenu:
    showSettings: false
"#,
    );
    let cfg = load_config(&p).unwrap();
    assert!(!cfg.ui.in_game_menu.show_settings);
    assert!(cfg.ui.in_game_menu.show_help);
    assert!(cfg.ui.in_game_menu.show_about_game);
}

#[test]
fn config_with_executable_paths_containing_spaces_and_unicode() {
    // LAUNCH-14: serde round-trips bytes verbatim.
    let dir = TempDir::new().unwrap();
    let p = write_config(
        &dir,
        r#"
categories:
  - id: arcade
    label: Arcade
    sortOrder: 0
games:
  - id: u
    title: "ユニコード Game"
    developer: ストゥディオ
    players: "1"
    country: JP
    releaseDate: "2024"
    categoryId: arcade
    launcher:
      type: executable
      path: "/opt/Tony Hawk's Pro Skater 4/run.sh"
      args:
        - "--lang=日本語"
    description: ["x"]
"#,
    );
    let cfg = load_config(&p).unwrap();
    let g = &cfg.games[0];
    assert_eq!(g.title, "ユニコード Game");
    match &g.launcher {
        sidequest_launcher_lib::Launcher::Executable { path, args } => {
            assert_eq!(path, "/opt/Tony Hawk's Pro Skater 4/run.sh");
            assert_eq!(args[0], "--lang=日本語");
        }
        other => panic!("expected Executable, got {other:?}"),
    }
}
