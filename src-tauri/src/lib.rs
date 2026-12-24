// SPDX-License-Identifier: GPL-3.0-or-later
// SideLauncher targets Linux exclusively at the moment. Several modules
// depend on `/proc` (game_process, window_utils, proc), `pactl`
// (commands::get_volume / set_volume), `systemctl` (effects), and the
// window-focus tools `qdbus6` / `xdotool` / `wmctrl` (window_utils). Failing fast at compile-time on other targets is much
// kinder than producing a binary that crashes the moment a user tries to
// adjust volume or launch a game.
//
// Lifting this restriction is intentionally out of scope for now.
#[cfg(not(target_os = "linux"))]
compile_error!(
    "SideLauncher currently only supports Linux. \
     See docs/development.md for the platform support matrix."
);

mod audio;
mod autostart;
mod browser;
mod commands;
// `config`, `playtime`, `proc`, and `steam` are exposed so integration tests
// in `tests/` can drive them with real OS resources (spawned binaries,
// /proc inspection, on-disk config files). They were `mod` originally; the
// public surface still mostly flows through `lib::run()`, but exposing the
// pure-logic modules makes the test plan's §11.3 cases tractable.
pub mod config;
mod controller;
mod effects;
pub mod game_process;
pub mod games;
mod launch;
pub mod library;
mod library_watch;
mod logging;
pub mod memory_cards;
mod mqtt;
mod mqtt_state;
pub mod playtime;
pub mod proc;
pub mod remote;
pub mod save_files;
mod share_button;
pub mod steam;
pub mod system_updates;
mod thumbnails;
mod toast;
mod types;
mod updater;
mod util;
mod webview_report;
mod webview_watchdog;
mod window_utils;
mod yaml_size;

// Re-export the few types integration tests need at crate root.
pub use types::{Category, Game, LaunchOption, Launcher, LauncherError, LauncherStatus};

use game_process::GameProcessManager;
use playtime::PlaytimeStore;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use tauri::Manager;

/// Which directory an asset scheme serves from.
#[derive(Clone, Copy)]
enum AssetRoot {
    /// `game-asset://games/<id>/<file>` → `<gamesDir>/<id>/<file>`. The
    /// `games` authority is a discardable placeholder.
    Games,
    /// `app-asset://<file>` → `<appDataDir>/<file>`.
    AppData,
}

/// Shared body of the `game-asset://` and `app-asset://` URI scheme
/// handlers. Resolves the request path under the [`AssetRoot`], reads the
/// file, and returns a Tauri HTTP response with the right content-type.
/// The games directory is whatever [`AppState::games_dir`] says (the
/// `games/` folder next to the loaded config); `AppData` serves launcher-wide
/// branding such as the notch logo.
///
/// `<scheme>://foo.png` parses with `foo.png` in the authority and an
/// empty path, while `<scheme>://dir/foo.png` puts `dir` in the authority
/// and `/foo.png` in the path. For `app-asset://` we therefore combine
/// authority and path so a bare `app-asset://logo.png` resolves; for
/// `game-asset://` we use the path only.
///
/// Security: the file is opened first and the *open handle* is then checked
/// to live inside the (canonicalised) base directory - for `game-asset://`
/// that is the requested package's own folder - so no symlink swap can
/// slip between the check and the read. A request containing `..` segments -
/// or any other path that escapes the sandbox - yields 403.
fn serve_app_data_file(
    app: &tauri::AppHandle,
    request: tauri::http::Request<Vec<u8>>,
    root: AssetRoot,
) -> tauri::http::Response<Vec<u8>> {
    fn empty(status: u16) -> tauri::http::Response<Vec<u8>> {
        tauri::http::Response::builder()
            .status(status)
            .body(vec![])
            .unwrap_or_else(|_| tauri::http::Response::new(vec![]))
    }

    let uri = request.uri();
    let raw_relative = match root {
        AssetRoot::Games => uri.path().trim_start_matches('/').to_string(),
        AssetRoot::AppData => {
            let authority = uri.authority().map(|a| a.as_str()).unwrap_or("");
            let path = uri.path();
            format!("{}{}", authority, path)
                .trim_start_matches('/')
                .trim_end_matches('/')
                .to_string()
        }
    };

    let relative = match percent_decode(&raw_relative) {
        Some(s) => s,
        None => {
            log::warn!("asset scheme: invalid percent-encoding in URI {}", uri);
            return empty(400);
        }
    };

    // Reject NUL bytes, absolute paths and any `..` component up front so
    // we never even build a path that points outside the sandbox.
    if relative.contains('\0') {
        log::warn!("asset scheme: NUL byte in URI {}", uri);
        return empty(400);
    }
    let candidate = std::path::Path::new(&relative);
    if candidate.is_absolute()
        || candidate
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        log::warn!("asset scheme: traversal attempt in URI {}", uri);
        return empty(403);
    }

    // Only package images have thumbnails (the carousel and launch tiles).
    let mut thumbnail: Option<(PathBuf, u32)> = None;
    let (base, file_path) = match root {
        AssetRoot::Games => {
            let games_dir = match app.try_state::<AppState>() {
                Some(state) => {
                    thumbnail = thumbnails::requested_size(uri.query())
                        .map(|size| (thumbnails::cache_dir(&state.app_data_dir), size));
                    state.games_dir.clone()
                }
                None => {
                    log::warn!("asset scheme: request before the launcher finished booting");
                    return empty(503);
                }
            };
            match game_asset_location(&games_dir, &relative) {
                Some(found) => found,
                None => {
                    log::warn!("asset scheme: not a game package path in URI {}", uri);
                    return empty(403);
                }
            }
        }
        AssetRoot::AppData => match app.path().app_data_dir() {
            Ok(dir) => {
                let file_path = dir.join(&relative);
                (dir, file_path)
            }
            Err(e) => {
                log::warn!("asset scheme: could not resolve app data dir: {}", e);
                return empty(500);
            }
        },
    };

    // Canonicalise and require the result to live under `base`. The base
    // itself is canonicalised first so symlinked appdata dirs don't
    // produce spurious mismatches.
    let canon_base = match std::fs::canonicalize(&base) {
        Ok(p) => p,
        Err(e) => {
            log::warn!(
                "asset scheme: could not canonicalise base {:?}: {}",
                base,
                e
            );
            return empty(500);
        }
    };
    // Open first, then authorise what we opened. Canonicalising a path and
    // reading it in a second syscall leaves a window in which another local
    // process can swap the path for a symlink pointing outside the sandbox;
    // `/proc/self/fd/<n>` names the inode this handle already holds, so the
    // path we check is by construction the one we serve.
    let mut file = match std::fs::File::open(&file_path) {
        Ok(f) => f,
        Err(e) => {
            log::warn!("asset scheme: failed to open {:?}: {}", file_path, e);
            return empty(404);
        }
    };
    let canon_path = match resolved_open_path(&file) {
        Ok(p) => p,
        Err(e) => {
            log::warn!(
                "asset scheme: could not resolve open handle for {:?}: {}",
                file_path,
                e
            );
            return empty(500);
        }
    };
    if !canon_path.starts_with(&canon_base) {
        log::warn!(
            "asset scheme: refusing path outside base ({:?} not under {:?})",
            canon_path,
            canon_base
        );
        return empty(403);
    }

    let metadata = match file.metadata() {
        Ok(m) if m.is_dir() => {
            log::warn!(
                "asset scheme: refusing to serve directory {:?} (request URI: {})",
                canon_path,
                request.uri()
            );
            return empty(404);
        }
        Ok(m) => m,
        Err(e) => {
            log::warn!("asset scheme: failed to stat {:?}: {}", canon_path, e);
            return empty(500);
        }
    };

    // Media-extension allowlist doubling as the mime map. Defence in depth:
    // the appdata root also holds config.yaml (potentially with MQTT
    // credentials), playtime.json, and the log files - none of which an
    // `app-asset://` URI has any business serving, even though the CSP
    // already confines these schemes to img-src/media-src.
    let mime_type = match asset_mime_type(&canon_path) {
        Some(m) => m,
        None => {
            log::warn!(
                "asset scheme: refusing non-media file {:?} (request URI: {})",
                canon_path,
                request.uri()
            );
            return empty(403);
        }
    };

    let mut content = Vec::new();
    if let Err(e) = std::io::Read::read_to_end(&mut file, &mut content) {
        log::warn!("asset scheme: failed to read {:?}: {}", canon_path, e);
        return empty(404);
    }
    let (mime_type, content) = match thumbnail
        .and_then(|(dir, size)| thumbnails::get(&dir, &canon_path, &metadata, &content, size))
    {
        Some(thumbnail) => (thumbnail.mime, thumbnail.bytes),
        None => (mime_type, content),
    };
    tauri::http::Response::builder()
        .header("Content-Type", mime_type)
        // SVG is in the allowlist, and an SVG can carry <script>. It can't
        // run today: the CSP grants these schemes in img-src/media-src only,
        // and scripts never execute in an <img>. These two headers keep that
        // true if the document ever navigates to, embeds, or <object>s an
        // asset URL - the sandbox denies scripting on the response itself,
        // and nosniff stops a mislabelled body being re-typed as HTML.
        .header("X-Content-Type-Options", "nosniff")
        .header("Content-Security-Policy", "default-src 'none'; sandbox")
        .body(content)
        .unwrap_or_else(|_| tauri::http::Response::new(vec![]))
}

/// Splits a `game-asset://` path (`<id>/<file>`) into the package folder,
/// which becomes the sandbox base, and the file inside it. Scoping the base
/// to one package rather than the whole games directory means a symlink in
/// one package can't serve a sibling's files, and folders that aren't
/// packages (`.remote-staging/`) aren't reachable at all.
fn game_asset_location(games_dir: &std::path::Path, relative: &str) -> Option<(PathBuf, PathBuf)> {
    let (id, file) = relative.split_once('/')?;
    if !games::is_valid_game_id(id) || file.is_empty() {
        return None;
    }
    let base = games_dir.join(id);
    let file_path = base.join(file);
    Some((base, file_path))
}

/// Absolute path of an already-open file, read back from
/// `/proc/self/fd/<n>`. Linux-only, which the crate already is.
fn resolved_open_path(file: &std::fs::File) -> std::io::Result<PathBuf> {
    use std::os::fd::AsRawFd;
    std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

/// Maps a media file extension to its mime type; `None` for anything the
/// asset schemes refuse to serve.
fn asset_mime_type(path: &std::path::Path) -> Option<&'static str> {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => Some("image/png"),
        Some("jpg") | Some("jpeg") => Some("image/jpeg"),
        Some("gif") => Some("image/gif"),
        Some("webp") => Some("image/webp"),
        Some("avif") => Some("image/avif"),
        Some("bmp") => Some("image/bmp"),
        Some("svg") => Some("image/svg+xml"),
        _ => None,
    }
}

/// Minimal percent-decoder for asset URIs. Returns `None` on malformed
/// `%xx` sequences. Kept local so we don't pull a URL crate just for
/// this; the input is ASCII paths under our control.
fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hi = (bytes[i + 1] as char).to_digit(16)?;
            let lo = (bytes[i + 2] as char).to_digit(16)?;
            out.push(((hi << 4) | lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Whether the webview may navigate to `url`. Only the launcher's own pages
/// qualify: the bundled frontend (`tauri://localhost`) and, in dev builds,
/// the Vite dev server.
///
/// Help pages, game descriptions and the licenses table all render links.
/// A click (mouse or touchscreen) would otherwise replace the whole launcher
/// with that website, and a cabinet has no browser chrome to get back.
fn is_app_url(url: &tauri::Url, dev: bool) -> bool {
    match url.scheme() {
        "tauri" => true,
        "about" => url.path() == "blank",
        "http" => dev && url.host_str() == Some("localhost"),
        _ => false,
    }
}

fn navigation_guard<R: tauri::Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::new("navigation-guard")
        .on_navigation(|_webview, url| {
            let allowed = is_app_url(url, cfg!(dev));
            if !allowed {
                log::warn!("blocked navigation away from the launcher: {url}");
            }
            allowed
        })
        .build()
}

/// `sidequest-launcher --screenshot` (bound to the Print key by the machine
/// setup) asks the running launcher for a screenshot.
const SCREENSHOT_FLAG: &str = "--screenshot";

pub struct AppState {
    pub controller_count: std::sync::atomic::AtomicUsize,
    pub game_process: Arc<GameProcessManager>,
    /// The installed games and their categories, reloaded while the launcher
    /// runs ([`library`]).
    pub library: Arc<library::LibraryStore>,
    pub shared: Arc<mqtt_state::SharedLauncherState>,
    pub runners: config::RunnersConfig,
    pub app_data_dir: PathBuf,
    /// Where the game packages live (`games/` next to the loaded config).
    pub games_dir: PathBuf,
    pub ui_config: config::UiConfig,
    pub playtime: Arc<PlaytimeStore>,
    /// Runtime flag toggled by the Settings menu (`set_vibration_enabled`
    /// command) and read by the controller thread on every nav event.
    /// Initialised from `controller.vibration` in the config; the frontend
    /// overrides on startup with the localStorage-persisted user choice.
    pub vibration_enabled: Arc<AtomicBool>,
    /// Temporary suppression flag (`set_vibration_suppressed` command) used
    /// by views that handle their own input - currently the easter-egg
    /// overlay, which reads sticks directly via the browser Gamepad API
    /// and doesn't want the rumble pulses from gilrs's nav events.
    /// Orthogonal to `vibration_enabled` so the user's persisted choice is
    /// preserved across the toggle.
    pub vibration_suppressed: Arc<AtomicBool>,
    /// Flipped to `true` by the Tauri `RunEvent::ExitRequested` hook to
    /// tell long-running threads (controller, foreground enforcer) to
    /// drop their handles and return cleanly. Best-effort - process exit
    /// will reap any thread that doesn't notice in time.
    pub shutdown: Arc<AtomicBool>,
    /// Set while the game is frozen *because of* the MQTT lock, as opposed
    /// to the in-game menu or idle prompt having paused it first. Unlocking
    /// only resumes a pause the lock itself caused. Held while the game is
    /// frozen or resumed for the lock or the menu.
    pub paused_by_lock: Mutex<bool>,
    /// Destructive system actions (launcher restart, reboot, poweroff)
    /// behind the [`effects::ActionEffects`] trait - the single
    /// implementation shared by the MQTT dispatcher and the Settings-menu
    /// commands, so the "don't wait() on systemctl" subtleties live in one
    /// place.
    pub effects: Arc<dyn effects::ActionEffects>,
    /// Remote management (`remote:` in config.yaml); `None` when disabled.
    pub remote: Option<Arc<remote::Remote>>,
    /// Updates of the operating system (`systemUpdates:` in config.yaml).
    pub system_updates: Arc<system_updates::SystemUpdates>,
    /// The launcher's own updates (`updater:` in config.yaml).
    pub launcher_updates: Arc<updater::LauncherUpdates>,
    /// Exchanges save files around a launch; the players' store when player
    /// sign-in is on.
    pub saves: Arc<remote::saves::Saves>,
    /// Shared / preset / personal memory cards of emulator launches.
    pub memory_cards: Arc<memory_cards::MemoryCards>,
    /// Set to ask the controller thread for one confirmation rumble on every
    /// pad (a screenshot was taken - the launcher isn't on screen in-game).
    pub feedback_pulse: Arc<AtomicBool>,
}

pub fn run() {
    // Started as the toast helper (toast.rs): draw it and leave.
    if let Some(code) = toast::run_from_args(std::env::args().skip(1)) {
        std::process::exit(code);
    }

    // rustls is built with both ring (tauri-plugin-updater asks for it) and
    // aws-lc-rs (rumqttc's), so it has no default provider of its own: pick
    // one before the updater, remote management or MQTT over TLS need it.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();

    // CLI args are parsed up-front so `--log-level` is honoured even if
    // anything that follows panics. The full logger plugin is wired into the
    // Tauri builder a few lines below; we peek the level/file from config
    // here so it can be registered with the right values from the very first
    // log line. If the peek fails (missing file, malformed YAML) we fall back
    // to defaults - the real `load_config` call inside `setup()` will surface
    // the parse error properly once logging is up.
    let cli_opts = logging::parse_cli();

    let early_app_data_dir = config::early_app_data_dir()
        .unwrap_or_else(|| std::env::temp_dir().join("sidequest-launcher"));
    let _ = std::fs::create_dir_all(&early_app_data_dir);
    // Same resolution order as `ensure_config` (dev builds prefer
    // ./config.yaml) so the early-boot settings come from the file the rest
    // of the launcher will actually load.
    let config_override = cli_opts.config.clone();
    let early_config_path =
        config::resolve_config_path(&early_app_data_dir, config_override.as_deref());

    let peek = config::read_early_peek(&early_config_path);
    // Without its DMA-BUF renderer WebKitGTK draws and composites the whole
    // page on the CPU, which cannot hold 60 fps: opt-in only, for machines
    // whose GPU driver leaves the window blank. Set before the webview (and
    // any thread) exists.
    #[cfg(target_os = "linux")]
    if peek.software_rendering {
        unsafe {
            std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
        }
    }
    let pre_log_level = peek.log_level.unwrap_or_else(|| "info".to_string());
    let pre_log_file = peek.log_file;
    let pre_log_retention = peek.log_retention_days;
    let (log_plugin, log_problem) = logging::build_plugin(
        &cli_opts,
        &pre_log_level,
        pre_log_file.as_deref(),
        pre_log_retention,
        &early_app_data_dir,
    );
    let autostart_args = peek.autostart_args;
    // `tauri_plugin_autostart::init` takes `Option<Vec<&'static str>>` because
    // it stores the args inside the plugin state for the whole process. We
    // leak each String into a `'static` slice - fine because there's a fixed
    // number of them (typically zero or one) and they live exactly as long
    // as the process anyway.
    let autostart_args_static: Vec<&'static str> = autostart_args
        .into_iter()
        .map(|s| -> &'static str { Box::leak(s.into_boxed_str()) })
        .collect();

    tauri::Builder::default()
        // Single-instance MUST be the first plugin registered - its
        // initialisation hijacks the launch when a second process is
        // detected and shuts that process down before any other plugin
        // gets to spend cycles on it.
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            if args.iter().any(|a| a == SCREENSHOT_FLAG) {
                remote::request_screenshot(app);
                return;
            }
            log::info!(
                "single-instance: second launch detected, focusing existing launcher window"
            );
            // Make sure the running launcher comes to the foreground so the
            // user notices their click did something. Best-effort - if the
            // compositor refuses the activation, the user just sees nothing.
            window_utils::focus_launcher(app);
            if let Some(win) = app.get_webview_window("main") {
                let _ = win.show();
                let _ = win.unminimize();
                let _ = win.set_focus();
            }
        }))
        // Unified logging plugin: receives both backend `log::*!` calls and
        // frontend `log.info()` calls and writes them to stderr + the
        // configured log file. Level/file values come from the early peek
        // above; the real config load happens inside `setup()`.
        .plugin(log_plugin.build())
        .register_asynchronous_uri_scheme_protocol("game-asset", |ctx, request, responder| {
            // Resolves under the games directory. Used for per-game
            // assets (covers, logos, screenshots, …). A thumbnail may have
            // to be made first (decode + scale a large image), which must
            // not hold up the main thread the window is drawn on.
            if thumbnails::requested_size(request.uri().query()).is_some() {
                let app = ctx.app_handle().clone();
                std::thread::spawn(move || {
                    responder.respond(serve_app_data_file(&app, request, AssetRoot::Games));
                });
            } else {
                responder.respond(serve_app_data_file(
                    ctx.app_handle(),
                    request,
                    AssetRoot::Games,
                ));
            }
        })
        .register_uri_scheme_protocol("app-asset", |ctx, request| {
            // Resolves under <appDataDir>/<path>. Used for launcher-wide
            // assets (notch logo, branding, …) that don't belong under
            // any specific game's directory.
            serve_app_data_file(ctx.app_handle(), request, AssetRoot::AppData)
        })
        .plugin(navigation_guard())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            if autostart_args_static.is_empty() {
                None
            } else {
                Some(autostart_args_static)
            },
        ))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .invoke_handler(tauri::generate_handler![
            commands::get_games,
            commands::get_categories,
            commands::get_controller_count,
            commands::launch_game,
            commands::stop_game,
            commands::restart_game,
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
            commands::set_vibration_suppressed,
            commands::get_player_state,
            commands::get_leaderboard,
            commands::player_login_start,
            commands::player_login_poll,
            commands::player_sign_out,
            commands::player_toggle_favorite,
            commands::easter_egg_found,
            commands::usage_count,
            commands::ui_heartbeat,
            commands::page_ready,
            // ── Debug-only inspection hook (stripped from release builds) ──
            #[cfg(debug_assertions)]
            commands::_test_inspect_state,
        ])
        .setup(move |app| {
            // Only reached when no launcher was running: a screenshot request
            // has nothing to capture, and must not start a launcher either.
            if std::env::args().any(|a| a == SCREENSHOT_FLAG) {
                log::info!("{SCREENSHOT_FLAG}: the launcher is not running - nothing to do");
                std::process::exit(0);
            }
            // Tauri's resolved appdata path will usually match
            // `early_app_data_dir` (both follow XDG conventions), but if they
            // diverge we honour Tauri's path here for the actual data files.
            // The log plugin has already been configured with the early path -
            // a one-off log line warning about the divergence is plenty.
            let app_data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&app_data_dir)?;
            if app_data_dir != early_app_data_dir {
                log::warn!(
                    "app data dir from Tauri ({}) differs from early peek ({}). Logs will be written to the early-peek path.",
                    app_data_dir.display(),
                    early_app_data_dir.display()
                );
            }

            if let Some(problem) = &log_problem {
                log::error!("{problem}");
            }

            let config_path = config::ensure_config(&app_data_dir, config_override.as_deref());

            log::info!("App data directory: {}", app_data_dir.display());
            log::info!("Loading config from {}", config_path.display());

            let launcher_config = config::load_config(&config_path).unwrap_or_else(|e| {
                log::error!("{}", e);
                // Write a human-readable sidecar so operators on a headless
                // arcade cabinet (no terminal, no log viewer) can SSH in
                // and discover why the screen stayed black.
                let sidecar = app_data_dir.join("config.error.txt");
                let _ = std::fs::write(
                    &sidecar,
                    format!(
                        "SideLauncher failed to start because config.yaml could not be loaded.\n\
                         \n\
                         Config path: {}\n\
                         Error:       {}\n\
                         \n\
                         Fix the YAML and restart the launcher. This file is overwritten on\n\
                         every failed start and can be safely deleted.\n",
                        config_path.display(),
                        e
                    ),
                );
                std::process::exit(1);
            });
            config::warn_if_credentials_exposed(&config_path, &launcher_config);

            let games_dir = config::games_dir(&config_path);
            if let Err(e) = std::fs::create_dir_all(&games_dir) {
                log::warn!("could not create {}: {e}", games_dir.display());
            }
            // Remote management (opt-in): apply a staged deployment before the
            // library is scanned. `None` - and nothing touched - when disabled.
            let mut remote_boot =
                remote::boot(&launcher_config.remote, &app_data_dir, &games_dir);
            if let Some(boot) = remote_boot.as_mut() {
                boot.manage_config(&config_path, &launcher_config);
            }
            let library = library::LibraryStore::load(
                &games_dir,
                launcher_config.categories.clone(),
                remote::boot_deployment(remote_boot.as_ref()),
            );
            let memory_cards =
                memory_cards::MemoryCards::new(&app_data_dir, &launcher_config.runners);
            let playtime = Arc::new(PlaytimeStore::load(app_data_dir.join("playtime.json")));
            let game_process = Arc::new(GameProcessManager::new(Arc::clone(&playtime)));
            let (system_updates, system_updates_worker) = system_updates::SystemUpdates::new(
                launcher_config.system_updates.clone(),
                &app_data_dir,
                Box::new(system_updates::Station {
                    app: app.handle().clone(),
                    cache: app_data_dir.join("cache").join("system-updates"),
                    language: launcher_config.ui.language.clone(),
                    locked: Mutex::default(),
                }),
            );
            let launcher_updates = updater::LauncherUpdates::new(&launcher_config.updater);
            let remote = remote_boot.map(|boot| {
                let mqtt = launcher_config.mqtt.as_ref().and_then(mqtt::status_identity);
                let emit_handle = app.handle().clone();
                let player_hooks = remote::PlayerHooks {
                    personal_games: remote::personal_games(&library.snapshot().games),
                    memory_cards: Arc::clone(&memory_cards),
                    emit: Box::new(move |event| {
                        use tauri::Emitter;
                        let _ = emit_handle.emit("player_changed", event);
                    }),
                };
                let state_handle = app.handle().clone();
                let running_game: remote::metrics::RunningGameFn = Box::new(move || {
                    let (id, secs) = state_handle
                        .try_state::<AppState>()?
                        .game_process
                        .running_game()?;
                    Some(remote::metrics::RunningGame { id, secs })
                });
                let (idle_handle, idle_process) = (app.handle().clone(), Arc::clone(&game_process));
                let packages_idle: remote::PackagesIdle = Box::new(move |change| {
                    idle_process.while_idle(|| {
                        // An exited game's saved files are still being put
                        // back into its package. When that failed (a full
                        // disk), it may work now; if not, the package waits.
                        let mounted = idle_handle.try_state::<AppState>().is_some_and(|s| {
                            let _ = s.saves.settle();
                            s.saves.is_mounted()
                        });
                        if !mounted {
                            change();
                        }
                        !mounted
                    }) == Some(true)
                });
                remote::Remote::start(
                    boot,
                    mqtt,
                    Arc::clone(&library),
                    player_hooks,
                    running_game,
                    packages_idle,
                    Arc::clone(&system_updates),
                    Arc::clone(&launcher_updates),
                )
            });
            // Presets, new games and common saves work without players (and
            // without remote: a common save then stays on this station).
            let saves = match remote.as_ref().and_then(|r| r.saves()) {
                Some(saves) => Arc::clone(saves),
                None => {
                    let paths = remote::model::RemotePaths::new(&app_data_dir, &games_dir);
                    let uploads = remote::uploads::Uploads::new(&paths);
                    let saves = remote::saves::Saves::new(
                        paths,
                        false,
                        uploads,
                        Arc::clone(&memory_cards),
                        std::collections::HashMap::new(),
                    );
                    saves.recover();
                    saves
                }
            };
            let remote_enabled = remote.is_some();

            let (publish_tx, publish_rx) = std::sync::mpsc::channel::<()>();
            let shared = mqtt_state::SharedLauncherState::new(publish_tx);
            let mqtt_config = launcher_config.mqtt.clone();
            let runners_for_mqtt = Arc::new(launcher_config.runners.clone());
            let controller_deadzone = launcher_config.controller.deadzone;
            let vibration_enabled = Arc::new(AtomicBool::new(launcher_config.controller.vibration));
            let vibration_suppressed = Arc::new(AtomicBool::new(false));
            let shutdown = Arc::new(AtomicBool::new(false));
            let feedback_pulse = Arc::new(AtomicBool::new(false));
            // Clone the sections we still need after `launcher_config` moves
            // into `AppState` - the updater and autostart helpers run last
            // because they need an `AppHandle`.
            let updater_for_setup = launcher_config.updater.clone();
            let autostart_for_setup = launcher_config.autostart.clone();
            let share_button_enabled = launcher_config.remote.player.share_button;

            let effects: Arc<dyn effects::ActionEffects> =
                Arc::new(effects::RealActionEffects::new(app.handle().clone()));

            let state = AppState {
                controller_count: std::sync::atomic::AtomicUsize::new(0),
                game_process,
                library: Arc::clone(&library),
                shared: Arc::clone(&shared),
                runners: launcher_config.runners,
                app_data_dir: app_data_dir.clone(),
                games_dir,
                ui_config: launcher_config.ui,
                playtime,
                vibration_enabled: Arc::clone(&vibration_enabled),
                vibration_suppressed: Arc::clone(&vibration_suppressed),
                shutdown: Arc::clone(&shutdown),
                paused_by_lock: Mutex::new(false),
                effects: Arc::clone(&effects),
                remote,
                system_updates,
                launcher_updates: Arc::clone(&launcher_updates),
                saves,
                memory_cards,
                feedback_pulse: Arc::clone(&feedback_pulse),
            };

            app.manage(state);

            let app_handle = app.handle().clone();
            let app_state = app.state::<AppState>();

            let _controller_handle = controller::spawn_controller_thread(
                app_handle.clone(),
                Arc::clone(&app_state.shared),
                controller_deadzone,
                Arc::clone(&vibration_enabled),
                Arc::clone(&vibration_suppressed),
                Arc::clone(&shutdown),
                feedback_pulse,
            );

            let players_on = app_state.remote.as_ref().is_some_and(|r| r.players().is_some());
            if share_button_enabled && players_on {
                share_button::spawn(app_handle.clone(), Arc::clone(&shutdown));
            } else {
                log::info!(
                    "share button: not read (player sign-in {}, remote.player.shareButton {})",
                    if players_on { "on" } else { "off" },
                    share_button_enabled
                );
            }

            {
                let emit_handle = app_handle.clone();
                library.on_change(move |_| {
                    use tauri::Emitter;
                    let _ = emit_handle.emit(library::LIBRARY_CHANGED_EVENT, ());
                });
            }
            if let Some(remote) = app_state.remote.as_ref() {
                let remote = Arc::clone(remote);
                library.on_change(move |now| remote.library_changed(now));
            }
            library_watch::spawn(Arc::clone(&library), Arc::clone(&shutdown));

            if let Some(mqtt_cfg) = mqtt_config {
                mqtt::spawn_mqtt_thread(
                    mqtt_cfg,
                    Arc::clone(&app_state.shared),
                    app_handle.clone(),
                    Arc::clone(&library),
                    Arc::clone(&app_state.game_process),
                    publish_rx,
                    runners_for_mqtt,
                    effects,
                    remote_enabled,
                );
            }

            // Best-effort: a misbehaving compositor (KWin mid-reconfigure, a
            // stuck X11 WM, polkit refusing the cursor change) should not
            // bring down the launcher. Log and continue - the user sees a
            // window rather than a dead process, and can still navigate.
            #[cfg(not(debug_assertions))]
            {
                if let Some(window) = app.get_webview_window("main") {
                    if let Err(e) = window.set_fullscreen(true) {
                        log::error!("failed to set fullscreen, continuing windowed: {}", e);
                    }
                    if let Err(e) = window.set_cursor_visible(false) {
                        log::error!("failed to hide cursor: {}", e);
                    }
                } else {
                    log::error!("main window not found at startup; window controls skipped");
                }
            }

            // Foreground enforcement loop. The launcher is meant to be the
            // only thing on screen for an arcade cabinet - if a notification
            // daemon, screen-locker, or another app steals focus while no
            // game is running, we want the launcher to grab focus back.
            // While a game *is* running, the game owns the foreground; we
            // intentionally skip the refocus call. Only enabled in release
            // builds because the dev window is usually not full-screen and
            // re-focus during `tauri dev` would fight with the editor.
            #[cfg(not(debug_assertions))]
            {
                let fg_handle = app.handle().clone();
                let fg_shutdown = Arc::clone(&shutdown);
                std::thread::spawn(move || {
                    // Initial delay so the first focus call lands after the
                    // window has actually finished mapping on the compositor.
                    std::thread::sleep(std::time::Duration::from_secs(2));
                    loop {
                        if fg_shutdown.load(std::sync::atomic::Ordering::Relaxed) {
                            return;
                        }
                        std::thread::sleep(std::time::Duration::from_secs(5));
                        let game_active = fg_handle
                            .try_state::<AppState>()
                            .map(|s| s.game_process.is_running())
                            .unwrap_or(false);
                        // A page opened with `cmd/open_url` stays in front
                        // of the launcher until it is closed.
                        if let Some(browser) = crate::browser::pid() {
                            crate::window_utils::focus_process(browser, &[]);
                        } else if !game_active {
                            crate::window_utils::focus_launcher(&fg_handle);
                        }
                    }
                });
            }

            // Restart the launcher if its page dies or hangs.
            let webview_health = Arc::new(webview_watchdog::WebviewHealth::default());
            app.manage(Arc::clone(&webview_health));
            if let Some(window) = app.get_webview_window("main") {
                webview_watchdog::watch_termination(&window, Arc::clone(&webview_health));
            }
            webview_watchdog::spawn(app.handle().clone(), webview_health, Arc::clone(&shutdown));

            // Reconcile the XDG autostart entry with the configured value.
            // Cheap on the happy path (already-in-sync → no-op), and means
            // toggling `autostart.enabled` in config.yaml + restarting the
            // launcher is enough to add/remove the autostart entry.
            autostart::reconcile(app.handle(), &autostart_for_setup);

            // Kick off the auto-update check on a background task. Honours
            // `updater.enabled` (no-op if disabled). The check waits
            // `updater.check_delay_secs` before hitting the network so the
            // first paint isn't competing for bandwidth.
            launcher_updates.spawn_auto_check(app.handle().clone(), updater_for_setup);

            system_updates_worker.spawn();

            Ok(())
        })
        .build(tauri::generate_context!())
        .unwrap_or_else(|e| {
            // Build failure means Tauri couldn't initialise - there is no
            // window to surface this on, so log loudly to the file/stderr
            // pipeline and abort with a non-zero exit code. We deliberately
            // do not panic: panicking inside `build()` produces a backtrace
            // that's noisier than the underlying error and isn't useful to
            // cabinet operators reading the log.
            log::error!("Tauri build failed: {}. The launcher cannot start.", e);
            // The logger may be what failed.
            eprintln!("The launcher cannot start: {e}");
            std::process::exit(2);
        })
        .run(|app_handle, event| {
            if let tauri::RunEvent::ExitRequested { .. } = event {
                // Flip the shutdown flag and give the long-running threads
                // (controller, foreground enforcer) a brief window to exit
                // cleanly. We don't `join` - the Tauri runtime is about to
                // tear down the process anyway - but giving the controller
                // thread a beat to observe the flag and close its gilrs
                // handles tidily is worth the ~50 ms.
                if let Some(state) = app_handle.try_state::<AppState>() {
                    state
                        .shutdown
                        .store(true, std::sync::atomic::Ordering::Relaxed);
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            // The last event: a restart starts the new launcher right after.
            if let tauri::RunEvent::Exit = event {
                util::keep_open_files_private();
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    // UNIT-R-04a: percent_decode round-trips and rejects malformed input.

    #[test]
    fn percent_decode_round_trips_space_slash_percent() {
        assert_eq!(percent_decode("hello%20world"), Some("hello world".into()));
        assert_eq!(percent_decode("a%2Fb"), Some("a/b".into()));
        assert_eq!(percent_decode("100%25"), Some("100%".into()));
    }

    #[test]
    fn percent_decode_passes_unencoded_chars_through() {
        assert_eq!(
            percent_decode("plain/path.png"),
            Some("plain/path.png".into())
        );
        assert_eq!(percent_decode(""), Some("".into()));
    }

    #[test]
    fn percent_decode_rejects_truncated_sequences() {
        assert_eq!(percent_decode("a%"), None);
        assert_eq!(percent_decode("a%2"), None);
    }

    #[test]
    fn percent_decode_rejects_invalid_hex() {
        assert_eq!(percent_decode("a%ZZ"), None);
        assert_eq!(percent_decode("a%Gx"), None);
    }

    #[test]
    fn percent_decode_handles_consecutive_encoded_bytes() {
        // UTF-8 emoji "🎮" = F0 9F 8E AE
        assert_eq!(percent_decode("%F0%9F%8E%AE"), Some("🎮".to_string()));
    }

    // SEC-15: the webview must never leave the launcher's own pages.

    #[test]
    fn is_app_url_allows_only_the_bundled_frontend_in_release() {
        let url = |s: &str| tauri::Url::parse(s).unwrap();
        assert!(is_app_url(&url("tauri://localhost/"), false));
        assert!(is_app_url(&url("tauri://localhost/index.html#help"), false));
        assert!(is_app_url(&url("about:blank"), false));

        for blocked in [
            "https://github.com/SideQuestBar/launcher",
            "http://example.com/",
            "http://localhost:1420/",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,<h1>x</h1>",
            "about:srcdoc",
            "game-asset://games/celeste/cover.png",
            "app-asset://logo.svg",
        ] {
            assert!(
                !is_app_url(&url(blocked), false),
                "{blocked} must be blocked"
            );
        }
    }

    #[test]
    fn is_app_url_allows_the_dev_server_only_in_dev_builds() {
        let url = |s: &str| tauri::Url::parse(s).unwrap();
        assert!(is_app_url(&url("http://localhost:1420/"), true));
        assert!(!is_app_url(&url("http://example.com/"), true));
        assert!(!is_app_url(&url("https://localhost/"), true));
        assert!(!is_app_url(&url("http://localhost.evil.example/"), true));
    }

    // SEC-14: the asset schemes only serve media extensions - config.yaml,
    // playtime.json, and log files under the appdata root must never be
    // reachable through `app-asset://`.

    #[test]
    fn asset_mime_type_allows_media_extensions_case_insensitively() {
        use std::path::Path;
        assert_eq!(asset_mime_type(Path::new("a/cover.png")), Some("image/png"));
        assert_eq!(
            asset_mime_type(Path::new("a/shot.JPEG")),
            Some("image/jpeg")
        );
        assert_eq!(
            asset_mime_type(Path::new("logo.SVG")),
            Some("image/svg+xml")
        );
        assert_eq!(asset_mime_type(Path::new("cover.avif")), Some("image/avif"));
    }

    // SEC-14b: the asset schemes authorise the open file description, not a
    // path that could be swapped for a symlink before the read.

    #[test]
    fn resolved_open_path_names_the_inode_actually_opened() {
        let base = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let secret = outside.path().join("secret.png");
        std::fs::write(&secret, b"nope").unwrap();
        let link = base.path().join("cover.png");
        std::os::unix::fs::symlink(&secret, &link).unwrap();

        let file = std::fs::File::open(&link).unwrap();
        let resolved = resolved_open_path(&file).unwrap();

        let canon_base = std::fs::canonicalize(base.path()).unwrap();
        assert_eq!(resolved, std::fs::canonicalize(&secret).unwrap());
        assert!(
            !resolved.starts_with(&canon_base),
            "a symlinked-out asset must fail the base check"
        );
    }

    #[test]
    fn resolved_open_path_round_trips_a_regular_file() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("logo.png");
        std::fs::write(&f, b"x").unwrap();
        let resolved = resolved_open_path(&std::fs::File::open(&f).unwrap()).unwrap();
        assert_eq!(resolved, std::fs::canonicalize(&f).unwrap());
    }

    // SEC-14c: `game-asset://` is sandboxed to the one package it names.
    #[test]
    fn game_asset_location_scopes_the_base_to_one_package() {
        use std::path::Path;
        let games = Path::new("/srv/games");
        assert_eq!(
            game_asset_location(games, "celeste/help/map.png"),
            Some((
                PathBuf::from("/srv/games/celeste"),
                PathBuf::from("/srv/games/celeste/help/map.png")
            ))
        );
        for refused in [
            "celeste",
            "celeste/",
            ".remote-staging/pkgs/celeste/cover.jpg",
            "-bad/cover.jpg",
            "/cover.jpg",
        ] {
            assert_eq!(game_asset_location(games, refused), None, "{refused}");
        }
    }

    #[test]
    fn asset_mime_type_refuses_non_media_files() {
        use std::path::Path;
        assert_eq!(asset_mime_type(Path::new("config.yaml")), None);
        assert_eq!(asset_mime_type(Path::new("playtime.json")), None);
        assert_eq!(asset_mime_type(Path::new("logs/launcher.log")), None);
        assert_eq!(asset_mime_type(Path::new("no_extension")), None);
    }
}
