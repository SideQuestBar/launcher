// SPDX-License-Identifier: GPL-3.0-or-later
// SideLauncher targets Linux exclusively at the moment. Several modules
// depend on `/proc` (game_process, window_utils, proc), `pactl`
// (commands::get_volume / set_volume), `systemctl` (effects), and the
// compositor-specific tools `xdotool` / `hyprctl` / `swaymsg` / `qdbus6`
// (window_utils). Failing fast at compile-time on other targets is much
// kinder than producing a binary that crashes the moment a user tries to
// adjust volume or launch a game.
//
// Lifting this restriction is intentionally out of scope for the 0.1
// release; tracked as a follow-up in `docs/REFACTOR_PLAN.md`.
#[cfg(not(target_os = "linux"))]
compile_error!(
    "SideLauncher currently only supports Linux. \
     See docs/development.md for the platform support matrix."
);

mod commands;
mod config;
mod controller;
mod effects;
mod game_process;
mod logging;
mod mqtt;
mod mqtt_state;
mod playtime;
mod proc;
mod steam;
mod types;
mod window_utils;

use game_process::GameProcessManager;
use playtime::PlaytimeStore;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use tauri::Manager;
use types::{Category, Game};

/// Shared body of the `game-asset://` and `app-asset://` URI scheme
/// handlers. Resolves the request path under `<appDataDir>/[<subdir>/]`,
/// reads the file, and returns a Tauri HTTP response with the right
/// content-type. `subdir = Some("games")` mirrors the legacy
/// `game-asset://` layout; `None` serves files straight from the appdata
/// root, which is what the notch logo / launcher-wide branding wants.
fn serve_app_data_file(
    app: &tauri::AppHandle,
    request: tauri::http::Request<Vec<u8>>,
    subdir: Option<&str>,
) -> tauri::http::Response<Vec<u8>> {
    let path = request.uri().path().to_string();
    let file_path = match app.path().app_data_dir() {
        Ok(dir) => {
            let base = match subdir {
                Some(sub) => dir.join(sub),
                None => dir,
            };
            base.join(path.trim_start_matches('/'))
        }
        Err(e) => {
            log::warn!("asset scheme: could not resolve app data dir: {}", e);
            return tauri::http::Response::builder()
                .status(500)
                .body(vec![])
                .unwrap();
        }
    };
    let mime_type = match file_path.extension().and_then(|e| e.to_str()) {
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("svg") => "image/svg+xml",
        _ => "application/octet-stream",
    };
    match std::fs::read(&file_path) {
        Ok(content) => tauri::http::Response::builder()
            .header("Content-Type", mime_type)
            .body(content)
            .unwrap(),
        Err(e) => {
            log::warn!("asset scheme: failed to read {:?}: {}", file_path, e);
            tauri::http::Response::builder()
                .status(404)
                .body(vec![])
                .unwrap()
        }
    }
}

pub struct AppState {
    pub controller_count: Arc<Mutex<usize>>,
    pub game_process: Arc<GameProcessManager>,
    pub games: Vec<Game>,
    pub categories: Vec<Category>,
    pub shared: Arc<mqtt_state::SharedLauncherState>,
    pub runners: config::RunnersConfig,
    pub app_data_dir: PathBuf,
    pub ui_config: config::UiConfig,
    pub playtime: Arc<PlaytimeStore>,
    /// Runtime flag toggled by the Settings menu (`set_vibration_enabled`
    /// command) and read by the controller thread on every nav event.
    /// Initialised from `controller.vibration` in the config; the frontend
    /// overrides on startup with the localStorage-persisted user choice.
    pub vibration_enabled: Arc<AtomicBool>,
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(target_os = "linux")]
    unsafe {
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    }

    // CLI args are parsed up-front so `--log-level` is honoured even if
    // anything that follows panics. Actual logger initialisation is deferred
    // until inside `setup()` because we want the log file to live alongside
    // the rest of the app data — and that path isn't known until then.
    let cli_opts = logging::parse_cli();

    tauri::Builder::default()
        .register_uri_scheme_protocol("game-asset", |ctx, request| {
            // Resolves under <appDataDir>/games/<path>. Used for per-game
            // assets (covers, logos, screenshots, …).
            serve_app_data_file(ctx.app_handle(), request, Some("games"))
        })
        .register_uri_scheme_protocol("app-asset", |ctx, request| {
            // Resolves under <appDataDir>/<path>. Used for launcher-wide
            // assets (notch logo, branding, …) that don't belong under
            // any specific game's directory.
            serve_app_data_file(ctx.app_handle(), request, None)
        })
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            commands::get_games,
            commands::get_categories,
            commands::get_controller_count,
            commands::launch_game,
            commands::stop_game,
            commands::notify_selected_game,
            commands::get_ui_config,
            commands::get_help_content,
            commands::get_licenses_content,
            commands::get_volume,
            commands::set_volume,
            commands::system_shutdown,
            commands::system_restart,
            commands::restart_launcher,
            commands::open_ingame_menu,
            commands::close_ingame_menu,
            commands::notify_pre_launching,
            commands::cancel_pre_launching,
            commands::notify_slideshow_active,
            commands::trigger_ingame_idle_prompt,
            commands::resolve_ingame_idle_prompt,
            commands::get_playtimes,
            commands::apply_lock,
            commands::get_vibration_enabled,
            commands::set_vibration_enabled,
        ])
        .setup(move |app| {
            let app_data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&app_data_dir)?;
            std::fs::create_dir_all(app_data_dir.join("games"))?;

            // Bring up logging as early as possible so config loading itself
            // is logged. The level comes from the loaded config when
            // available, but we have a chicken/egg problem: the file lives
            // in app_data_dir, which is only known here. We do a "first
            // pass" init using compiled defaults + CLI/env, then re-run
            // after config load is intentionally not supported (logger is
            // one-shot). The CLI flag and `RUST_LOG` env var still win.
            let config_path = config::ensure_config(&app_data_dir);

            // Pre-read the config-level log level so we can honour
            // `logging.level` without having to parse the full file twice.
            let pre_config_level =
                config::read_log_level(&config_path).unwrap_or_else(|| "info".to_string());
            logging::init(&cli_opts, &pre_config_level, None, &app_data_dir);

            log::info!("App data directory: {}", app_data_dir.display());
            log::info!("Loading config from {}", config_path.display());

            let launcher_config = config::load_config(&config_path).unwrap_or_else(|e| {
                log::error!("{}", e);
                std::process::exit(1);
            });

            let (publish_tx, publish_rx) = std::sync::mpsc::channel::<()>();
            let shared = mqtt_state::SharedLauncherState::new(publish_tx);
            let mqtt_config = launcher_config.mqtt.clone();
            let games_for_mqtt = launcher_config.games.clone();
            let categories_for_mqtt = launcher_config.categories.clone();
            let runners_for_mqtt = Arc::new(launcher_config.runners.clone());
            let controller_deadzone = launcher_config.controller.deadzone;
            let vibration_enabled = Arc::new(AtomicBool::new(launcher_config.controller.vibration));

            let playtime = Arc::new(PlaytimeStore::load(app_data_dir.join("playtime.json")));

            let state = AppState {
                controller_count: Arc::new(Mutex::new(0)),
                game_process: Arc::new(GameProcessManager::new(Arc::clone(&playtime))),
                games: launcher_config.games,
                categories: launcher_config.categories,
                shared: Arc::clone(&shared),
                runners: launcher_config.runners,
                app_data_dir: app_data_dir.clone(),
                ui_config: launcher_config.ui,
                playtime,
                vibration_enabled: Arc::clone(&vibration_enabled),
            };

            app.manage(state);

            let app_handle = app.handle().clone();
            let app_state = app.state::<AppState>();

            controller::spawn_controller_thread(
                app_handle.clone(),
                Arc::clone(&app_state.shared),
                controller_deadzone,
                Arc::clone(&vibration_enabled),
            );

            if let Some(mqtt_cfg) = mqtt_config {
                let effects: Arc<dyn effects::ActionEffects> =
                    Arc::new(effects::RealActionEffects::new(app_handle.clone()));
                mqtt::spawn_mqtt_thread(
                    mqtt_cfg,
                    Arc::clone(&app_state.shared),
                    app_handle,
                    games_for_mqtt,
                    categories_for_mqtt,
                    Arc::clone(&app_state.game_process),
                    publish_rx,
                    runners_for_mqtt,
                    effects,
                );
            }

            #[cfg(not(debug_assertions))]
            {
                let window = app
                    .get_webview_window("main")
                    .expect("main window not found");
                window
                    .set_fullscreen(true)
                    .expect("failed to set fullscreen");
                window
                    .set_cursor_visible(false)
                    .expect("failed to hide cursor");
            }

            // Foreground enforcement loop. The launcher is meant to be the
            // only thing on screen for an arcade cabinet — if a notification
            // daemon, screen-locker, or another app steals focus while no
            // game is running, we want the launcher to grab focus back.
            // While a game *is* running, the game owns the foreground; we
            // intentionally skip the refocus call. Only enabled in release
            // builds because the dev window is usually not full-screen and
            // re-focus during `tauri dev` would fight with the editor.
            #[cfg(not(debug_assertions))]
            {
                let fg_handle = app.handle().clone();
                std::thread::spawn(move || {
                    // Initial delay so the first focus call lands after the
                    // window has actually finished mapping on the compositor.
                    std::thread::sleep(std::time::Duration::from_secs(2));
                    loop {
                        std::thread::sleep(std::time::Duration::from_secs(5));
                        let game_active = fg_handle
                            .try_state::<AppState>()
                            .map(|s| s.game_process.is_running())
                            .unwrap_or(false);
                        if !game_active {
                            crate::window_utils::focus_launcher(&fg_handle);
                        }
                    }
                });
            }

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
