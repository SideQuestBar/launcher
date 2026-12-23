// SPDX-License-Identifier: GPL-3.0-or-later
//! Integration tests for the full config loader, including tilde expansion
//! interactions across HOME-relative paths and the default-application
//! behaviour for omitted sections.

use serial_test::serial;
use sidequest_launcher_lib::config::{
    ensure_config, expand_tilde, games_dir, load_config, read_early_peek, resolve_config_path,
};
use sidequest_launcher_lib::games::load_library;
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
    games: [celeste]
  - label: RPG
"#,
    );
    let cfg = load_config(&p).unwrap();
    assert_eq!(cfg.categories.len(), 2);
    assert!(cfg.categories[1].games.is_empty());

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

// All setup-machine.sh writes is the path: DuckStation without `-batch` stays
// open when its game ends, and the launcher on "Playing".
#[test]
fn emulators_with_only_a_path_keep_their_default_arguments() {
    let dir = TempDir::new().unwrap();
    let p = write_config(
        &dir,
        r#"
runners:
  pcsx2:
    appImage: /home/arcade/.local/bin/PCSX2.AppImage
  duckstation:
    appImage: /home/arcade/.local/bin/DuckStation.AppImage
"#,
    );
    let runners = load_config(&p).unwrap().runners;
    assert!(runners.pcsx2.app_image.ends_with("PCSX2.AppImage"));
    assert_eq!(runners.pcsx2.default_args, ["-bigpicture", "-fullscreen"]);
    assert_eq!(runners.duckstation.default_args, ["-batch", "-fullscreen"]);

    let p = write_config(
        &dir,
        "runners: { pcsx2: { defaultArgs: [] }, duckstation: { defaultArgs: [-x] } }",
    );
    let runners = load_config(&p).unwrap().runners;
    assert!(runners.pcsx2.default_args.is_empty());
    assert_eq!(runners.duckstation.default_args, ["-x"]);
}

#[test]
#[serial]
fn default_config_written_on_first_run_loads_cleanly() {
    // The bundled template must parse under the current schema, or a fresh
    // install would fail to boot.
    let appdata = TempDir::new().unwrap();
    let neutral_cwd = TempDir::new().unwrap();
    let path = with_cwd(&neutral_cwd, || ensure_config(appdata.path(), None));
    let cfg = load_config(&path).expect("default config loads");
    assert!(cfg.categories.is_empty());
    assert_eq!(cfg.ui.language, "en");
}

#[test]
fn config_and_game_packages_load_together() {
    // The games directory is resolved next to the config file, and
    // categories reference packages by folder name.
    let dir = TempDir::new().unwrap();
    let p = write_config(
        &dir,
        r#"
categories:
  - label: Platformers
    games: [celeste]
  - label: Everything
    games: [hades, celeste]
"#,
    );
    for (id, title) in [("celeste", "Celeste"), ("hades", "Hades")] {
        let pkg = dir.path().join("games").join(id);
        std::fs::create_dir_all(pkg.join("screenshots")).unwrap();
        std::fs::write(
            pkg.join("manifest.yaml"),
            format!(
                "title: {title}\ndeveloper: Dev\nplayers: 1\ncountry: [US]\nreleaseDate: 2020\n\
                 launchers:\n  - type: steam\n    appId: 1\n"
            ),
        )
        .unwrap();
        std::fs::write(pkg.join("cover.jpg"), b"jpg").unwrap();
        std::fs::write(pkg.join("screenshots/1.jpg"), b"jpg").unwrap();
    }

    let cfg = load_config(&p).unwrap();
    let lib = load_library(&games_dir(&p), &cfg.categories);
    assert_eq!(lib.games.len(), 2);
    assert_eq!(lib.categories[0].id, "platformers");
    assert_eq!(lib.categories[1].game_ids, vec!["hades", "celeste"]);
    let celeste = lib.games.iter().find(|g| g.id == "celeste").unwrap();
    assert_eq!(
        celeste
            .cover_url
            .as_deref()
            .and_then(|u| u.split('?').next()),
        Some("game-asset://games/celeste/cover.jpg")
    );
    assert_eq!(celeste.screenshot_urls.len(), 1);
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
        "categories: []\nlogging:\n  level: debug\nautostart:\n  args: [\"--foo\"]\n",
    )
    .unwrap();

    let neutral_cwd = TempDir::new().unwrap();
    let (ensured, early) = with_cwd(&neutral_cwd, || {
        (
            ensure_config(appdata.path(), None),
            resolve_config_path(appdata.path(), None),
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
        "categories: []\nlogging:\n  level: error\n",
    )
    .unwrap();

    let cwd = TempDir::new().unwrap();
    std::fs::write(
        cwd.path().join("config.yaml"),
        "categories: []\nlogging:\n  level: trace\n",
    )
    .unwrap();

    let peek = with_cwd(&cwd, || {
        let path = resolve_config_path(appdata.path(), None);
        assert_eq!(path, ensure_config(appdata.path(), None));
        read_early_peek(&path)
    });
    assert_eq!(peek.log_level.as_deref(), Some("trace"));
}

#[test]
fn explicit_config_is_used_as_is_and_never_created() {
    // `--config`: the early peek and the real load agree on the file, its
    // games directory sits next to it, and neither it nor the default
    // config is created when it is missing.
    let appdata = TempDir::new().unwrap();
    let elsewhere = TempDir::new().unwrap();
    let explicit = elsewhere.path().join("station.yaml");

    let missing = ensure_config(appdata.path(), Some(&explicit));
    assert_eq!(missing, explicit);
    assert!(!explicit.exists());
    assert!(!appdata.path().join("config.yaml").exists());
    assert!(load_config(&missing).is_err());

    std::fs::write(&explicit, "ui:\n  language: fr\nlogging:\n  level: trace\n").unwrap();
    let path = ensure_config(appdata.path(), Some(&explicit));
    assert_eq!(path, resolve_config_path(appdata.path(), Some(&explicit)));
    assert_eq!(load_config(&path).unwrap().ui.language, "fr");
    assert_eq!(read_early_peek(&path).log_level.as_deref(), Some("trace"));
    assert_eq!(games_dir(&path), elsewhere.path().join("games"));
}

#[test]
#[serial]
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
fn manifest_with_executable_paths_containing_spaces_and_unicode() {
    // LAUNCH-14: serde round-trips bytes verbatim.
    let dir = TempDir::new().unwrap();
    let pkg = dir.path().join("u");
    std::fs::create_dir_all(&pkg).unwrap();
    std::fs::write(
        pkg.join("manifest.yaml"),
        r#"
title: "ユニコード Game"
developer: ストゥディオ
players: "1"
country: JP
releaseDate: "2024"
launchers:
  - type: executable
    path: "Tony Hawk's Pro Skater 4/run.sh"
    args:
      - "--lang=日本語"
description: ["x"]
"#,
    )
    .unwrap();
    let g = sidequest_launcher_lib::games::load_game(&pkg).unwrap().game;
    assert_eq!(g.title, "ユニコード Game");
    match &g.launch_options[0].launcher {
        sidequest_launcher_lib::Launcher::Executable { path, args, .. } => {
            assert_eq!(
                std::path::Path::new(path),
                pkg.join("Tony Hawk's Pro Skater 4/run.sh")
            );
            assert_eq!(args[0], "--lang=日本語");
        }
        other => panic!("expected Executable, got {other:?}"),
    }
}
