// SPDX-License-Identifier: GPL-3.0-or-later
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;
use tauri::Manager;

const LAUNCHER_TITLE: &str = "SideLauncher";

/// Upper bound on a single compositor helper call. These run on Tauri
/// command handlers, the controller thread and the MQTT thread, and every
/// one of them blocks for as long as the compositor's IPC is wedged (or, for
/// `xdotool --sync`, for as long as the WM refuses the activation). Past the
/// deadline the request has already been sent, so giving up loses nothing.
const HELPER_TIMEOUT: Duration = Duration::from_secs(2);

/// Runs a compositor helper with a bounded wait and returns its exit status
/// (as text, for logging) and stdout. A missing binary is the normal case on
/// every compositor but the one it belongs to, so failures only log at debug.
fn run_helper(program: &str, args: &[&str]) -> Option<(String, String)> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    match crate::util::run_with_timeout(&mut cmd, HELPER_TIMEOUT) {
        Ok((status, stdout)) => Some((status.to_string(), stdout)),
        Err(e) => {
            log::debug!("{program} {}: {e}", args.join(" "));
            None
        }
    }
}

enum Compositor {
    Hyprland,
    Sway,
    Kde,
    X11,
    WaylandUnknown,
}

fn detect() -> Compositor {
    // Hyprland: check env var first, then the IPC socket directory (absent when
    // launched from autostart / systemd without a full login-shell environment).
    if hyprland_sig().is_some() {
        return Compositor::Hyprland;
    }
    if std::env::var("SWAYSOCK").is_ok() {
        return Compositor::Sway;
    }
    // KDE Plasma: XDG_CURRENT_DESKTOP contains "KDE" or KDE_FULL_SESSION is set.
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    if desktop.to_ascii_uppercase().contains("KDE") || std::env::var("KDE_FULL_SESSION").is_ok() {
        return Compositor::Kde;
    }
    if std::env::var("WAYLAND_DISPLAY").is_ok() {
        return Compositor::WaylandUnknown;
    }
    Compositor::X11
}

// ── Hyprland helpers ────────────────────────────────────────────────────────

/// Directories Hyprland keeps its per-instance IPC sockets in, newest
/// layout first: `$XDG_RUNTIME_DIR/hypr` since Hyprland 0.40, `/tmp/hypr`
/// before that. The per-user runtime dir is preferred because `/tmp` is
/// world-writable - any local user can plant a directory there.
fn hyprland_instance_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty()) {
        dirs.push(PathBuf::from(runtime).join("hypr"));
    }
    dirs.push(PathBuf::from("/tmp/hypr"));
    dirs
}

fn first_subdir_name(dir: &Path) -> Option<String> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .find_map(|e| e.file_name().into_string().ok())
}

/// Returns the Hyprland instance signature, checking the env var first and
/// then scanning Hyprland's IPC socket directories as a fallback.
fn hyprland_sig() -> Option<String> {
    if let Ok(sig) = std::env::var("HYPRLAND_INSTANCE_SIGNATURE") {
        if !sig.is_empty() {
            return Some(sig);
        }
    }
    hyprland_instance_dirs()
        .iter()
        .find_map(|dir| first_subdir_name(dir))
}

/// Runs hyprctl, always passing `-i <sig>` so it works without the env var.
fn hyprctl(args: &[&str]) {
    let sig = hyprland_sig();
    let mut full: Vec<&str> = Vec::new();
    if let Some(sig) = sig.as_deref() {
        full.extend(["-i", sig]);
    }
    full.extend(args);
    if let Some((status, _)) = run_helper("hyprctl", &full) {
        log::info!("hyprctl {} → {}", args.join(" "), status);
    }
}

fn swaymsg(criteria: &str) {
    run_helper("swaymsg", &[&format!("[{criteria}] focus")]);
}

// ── KDE / KWin helpers ──────────────────────────────────────────────────────

/// Focuses a window by title substring using KWin's scripting DBus API.
///
/// KWin's Focus Stealing Prevention blocks ordinary xdg-activation requests
/// that lack a user-input serial (i.e. all requests from background threads).
/// The scripting API bypasses FSP and is part of KWin's stable public API.
pub(crate) fn kwin_focus_title(title: &str) {
    let escaped = title.replace('\\', "\\\\").replace('"', "\\\"");
    let script = format!(
        r#"var clients = workspace.windowList();
for (var i = 0; i < clients.length; i++) {{
    if (clients[i].caption.indexOf("{escaped}") !== -1) {{
        clients[i].minimized = false;
        workspace.activeWindow = clients[i];
        break;
    }}
}}"#
    );
    kwin_run_script(&script);
}

/// Focuses a window whose PID is in `pids` using KWin's scripting DBus API.
/// Accepts multiple candidates because the root process (e.g. a Steam reaper)
/// may have no window - the actual game window lives in a child process.
pub(crate) fn kwin_focus_pids(pids: &[u32]) {
    let pid_array = pids
        .iter()
        .map(|p| p.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let script = format!(
        r#"var targets = [{}];
var clients = workspace.windowList();
for (var i = 0; i < clients.length; i++) {{
    if (targets.indexOf(clients[i].pid) !== -1) {{
        clients[i].minimized = false;
        workspace.activeWindow = clients[i];
        break;
    }}
}}"#,
        pid_array
    );
    kwin_run_script(&script);
}

fn kwin_run_script(body: &str) {
    // Two concurrent callers (e.g. an MQTT-driven lock and a Mode-button
    // press) would otherwise stomp the same temp file mid-load. We tag each
    // invocation with a per-call unique suffix AND serialise the
    // load/start/unload sequence behind a process-global mutex so a slow
    // KWin doesn't see two scripts of the same name racing in.
    use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
    static CALL_SEQ: AtomicU64 = AtomicU64::new(0);
    static KWIN_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    let _serialise = match KWIN_LOCK.lock() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    let seq = CALL_SEQ.fetch_add(1, AtomicOrdering::Relaxed);
    let pid = std::process::id();
    let suffix = format!("{pid}-{seq}");
    let script_name = format!("sidequest-kwin-focus-{suffix}");

    // Prefer XDG_RUNTIME_DIR (owned by the user, always readable by KWin).
    let tmp = std::env::var("XDG_RUNTIME_DIR")
        .map(|d| format!("{d}/.sidequest-kwin-focus-{suffix}.js"))
        .unwrap_or_else(|_| format!("/tmp/.sidequest-kwin-focus-{suffix}.js"));

    // `create_new` + 0600 instead of `fs::write`: in the world-writable /tmp
    // fallback a pre-planted symlink or file at a predicted name could
    // otherwise redirect the write (and KWin would then execute attacker JS
    // as this user). Unlink first so a leftover from a crashed run doesn't
    // wedge focus forever; `create_new` still fails closed on a race.
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let _ = std::fs::remove_file(&tmp);
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)
        .and_then(|mut f| f.write_all(body.as_bytes()));
    if written.is_err() {
        log::warn!("kwin_run_script: failed to write {tmp}");
        return;
    }

    // Try qdbus6 first (Qt 6), fall back to qdbus (Qt 5 / compatibility alias).
    let qdbus = if run_helper("qdbus6", &["--version"]).is_some() {
        "qdbus6"
    } else {
        "qdbus"
    };
    let scripting = |method: &str, args: &[&str]| {
        let method = format!("org.kde.kwin.Scripting.{method}");
        let mut full = vec!["org.kde.KWin", "/Scripting", method.as_str()];
        full.extend(args);
        run_helper(qdbus, &full)
    };

    // Evict any stale script with the same name before loading.
    scripting("unloadScript", &[&script_name]);

    match scripting("loadScript", &[&tmp, &script_name]) {
        None => log::warn!("kwin loadScript failed"),
        Some((_, stdout)) => {
            log::info!("kwin loadScript → {:?}", stdout.trim());
            // KDE 6 removed per-script run(); scripts are started via the
            // global start() call on /Scripting.  KDE 5 exposed a run() method
            // on /Scripting/{id} - we skip that and always use start() which
            // works on both generations.
            let start = scripting("start", &[]);
            log::info!(
                "kwin start() → {}",
                start.map_or_else(|| "failed".to_string(), |(status, _)| status)
            );
            std::thread::sleep(Duration::from_millis(100));
            scripting("unloadScript", &[&script_name]);
        }
    }
    let _ = std::fs::remove_file(&tmp);
}

// ── Public API ──────────────────────────────────────────────────────────────

/// Raises the main launcher window above whatever is currently on screen.
pub(crate) fn focus_launcher(app_handle: &tauri::AppHandle) {
    log::info!("focus_launcher: compositor={}", compositor_name());
    match detect() {
        Compositor::Hyprland => {
            hyprctl(&[
                "dispatch",
                "focuswindow",
                &format!("title:{LAUNCHER_TITLE}"),
            ]);
        }
        Compositor::Sway => swaymsg(&format!("title=\"{LAUNCHER_TITLE}\"")),
        Compositor::Kde => {
            // KWin scripting via qdbus6 (native Wayland path).
            kwin_focus_title(LAUNCHER_TITLE);
            // xdotool / wmctrl work if the launcher is running via XWayland.
            // These are silent no-ops if the window isn't found on the X11 side.
            xdotool_focus(std::process::id(), true);
            run_helper("wmctrl", &["-a", LAUNCHER_TITLE]);
        }
        Compositor::X11 => {
            xdotool_focus(std::process::id(), true);
        }
        Compositor::WaylandUnknown => {
            // Best-effort: try both xdotool (XWayland) and swaymsg.
            xdotool_focus(std::process::id(), true);
            swaymsg(&format!("title=\"{LAUNCHER_TITLE}\""));
        }
    }
    // Tauri's xdg-activation request covers compositors with permissive FSP.
    if let Some(win) = app_handle.get_webview_window("main") {
        let _ = win.show();
        let _ = win.set_focus();
    }
}

/// Raises a game process window by PID (used when returning from the in-game menu).
///
/// The supplied `root_pid` may belong to a process that has no visible window
/// (e.g. a Steam reaper whose actual game lives several levels deep in its tree).
/// We scan the full descendant tree so we try every candidate.
pub(crate) fn focus_process(root_pid: u32) {
    let candidates = crate::proc::all_descendants(&crate::proc::LinuxProcSource, root_pid);
    log::info!(
        "focus_process: root={} candidates={:?} compositor={}",
        root_pid,
        candidates,
        compositor_name()
    );

    match detect() {
        Compositor::Hyprland => {
            for pid in &candidates {
                hyprctl(&["dispatch", "focuswindow", &format!("pid:{pid}")]);
            }
        }
        Compositor::Sway => {
            for pid in &candidates {
                swaymsg(&format!("pid={pid}"));
            }
        }
        Compositor::Kde => {
            // KWin script covers native Wayland windows; xdotool covers XWayland games.
            kwin_focus_pids(&candidates);
            for pid in &candidates {
                xdotool_focus(*pid, false);
            }
        }
        Compositor::X11 => {
            for pid in &candidates {
                xdotool_focus(*pid, false);
            }
        }
        Compositor::WaylandUnknown => {
            for pid in &candidates {
                xdotool_focus(*pid, false);
                swaymsg(&format!("pid={pid}"));
            }
        }
    }
}

fn xdotool_focus(pid: u32, sync: bool) {
    let pid = pid.to_string();
    let mut args = vec!["search", "--pid", &pid, "windowactivate"];
    // `--sync` blocks until the WM actually activates the window, which an
    // FSP-restricted WM can refuse forever; `run_helper` bounds the wait.
    if sync {
        args.push("--sync");
    }
    run_helper("xdotool", &args);
}

fn compositor_name() -> &'static str {
    match detect() {
        Compositor::Hyprland => "Hyprland",
        Compositor::Sway => "Sway",
        Compositor::Kde => "KDE",
        Compositor::X11 => "X11",
        Compositor::WaylandUnknown => "WaylandUnknown",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serial_test::serial;

    fn clear_compositor_env() {
        std::env::remove_var("HYPRLAND_INSTANCE_SIGNATURE");
        std::env::remove_var("SWAYSOCK");
        std::env::remove_var("XDG_CURRENT_DESKTOP");
        std::env::remove_var("KDE_FULL_SESSION");
        std::env::remove_var("WAYLAND_DISPLAY");
        // Keeps the Hyprland socket-directory fallback from detecting the
        // developer's own session.
        std::env::remove_var("XDG_RUNTIME_DIR");
    }

    #[test]
    fn first_subdir_name_skips_files_and_missing_dirs() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(first_subdir_name(dir.path()), None);
        std::fs::write(dir.path().join("hyprland.lock"), b"").unwrap();
        assert_eq!(first_subdir_name(dir.path()), None);
        std::fs::create_dir(dir.path().join("abc123_1700000000")).unwrap();
        assert_eq!(
            first_subdir_name(dir.path()),
            Some("abc123_1700000000".to_string())
        );
        assert_eq!(first_subdir_name(&dir.path().join("missing")), None);
    }

    #[test]
    #[serial]
    fn hyprland_instance_dirs_prefers_the_runtime_dir() {
        clear_compositor_env();
        assert_eq!(hyprland_instance_dirs(), vec![PathBuf::from("/tmp/hypr")]);
        std::env::set_var("XDG_RUNTIME_DIR", "/run/user/1000");
        assert_eq!(
            hyprland_instance_dirs(),
            vec![
                PathBuf::from("/run/user/1000/hypr"),
                PathBuf::from("/tmp/hypr")
            ]
        );
        clear_compositor_env();
    }

    #[test]
    #[serial]
    fn detect_hyprland_via_runtime_dir_socket_without_env_var() {
        // Autostart / systemd launches lose HYPRLAND_INSTANCE_SIGNATURE.
        clear_compositor_env();
        let runtime = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(runtime.path().join("hypr/abc123_1700000000")).unwrap();
        std::env::set_var("XDG_RUNTIME_DIR", runtime.path());
        assert_eq!(compositor_name(), "Hyprland");
        assert_eq!(hyprland_sig().as_deref(), Some("abc123_1700000000"));
        clear_compositor_env();
    }

    // UNIT-R-17: env-fixture matrix for compositor detection. Tests touch
    // process-global env vars and must therefore run serially.

    #[test]
    #[serial]
    fn detect_hyprland_via_env_var() {
        clear_compositor_env();
        std::env::set_var("HYPRLAND_INSTANCE_SIGNATURE", "abc123");
        assert_eq!(compositor_name(), "Hyprland");
        clear_compositor_env();
    }

    #[test]
    #[serial]
    fn detect_sway_via_swaysock() {
        clear_compositor_env();
        std::env::set_var("SWAYSOCK", "/run/sway-sock");
        assert_eq!(compositor_name(), "Sway");
        clear_compositor_env();
    }

    #[test]
    #[serial]
    fn detect_kde_via_xdg_current_desktop() {
        clear_compositor_env();
        std::env::set_var("XDG_CURRENT_DESKTOP", "KDE");
        assert_eq!(compositor_name(), "KDE");
        clear_compositor_env();
    }

    #[test]
    #[serial]
    fn detect_kde_via_kde_full_session() {
        clear_compositor_env();
        std::env::set_var("KDE_FULL_SESSION", "true");
        assert_eq!(compositor_name(), "KDE");
        clear_compositor_env();
    }

    #[test]
    #[serial]
    fn detect_xdg_current_desktop_kde_substring_match() {
        clear_compositor_env();
        // Real-world value is something like "KDE:wlroots".
        std::env::set_var("XDG_CURRENT_DESKTOP", "KDE:wlroots");
        assert_eq!(compositor_name(), "KDE");
        clear_compositor_env();
    }

    #[test]
    #[serial]
    fn detect_wayland_unknown_fallback() {
        clear_compositor_env();
        std::env::set_var("WAYLAND_DISPLAY", "wayland-0");
        assert_eq!(compositor_name(), "WaylandUnknown");
        clear_compositor_env();
    }

    #[test]
    #[serial]
    fn detect_falls_through_to_x11_when_nothing_set() {
        clear_compositor_env();
        assert_eq!(compositor_name(), "X11");
    }

    #[test]
    #[serial]
    fn hyprland_takes_precedence_over_other_vars() {
        clear_compositor_env();
        std::env::set_var("HYPRLAND_INSTANCE_SIGNATURE", "h1");
        std::env::set_var("SWAYSOCK", "/sock");
        std::env::set_var("XDG_CURRENT_DESKTOP", "KDE");
        assert_eq!(compositor_name(), "Hyprland");
        clear_compositor_env();
    }
}
