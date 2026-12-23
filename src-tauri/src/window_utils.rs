// SPDX-License-Identifier: GPL-3.0-or-later
use std::process::{Command, Stdio};
use std::sync::OnceLock;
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
/// (as text, for logging) and stdout. A missing binary is the normal case
/// for the helpers of the session type not in use, so failures only log at
/// debug.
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

/// The supported session types: KDE Plasma (Wayland, or X11 on Plasma 6.7
/// and older) and any X11 window manager. Other Wayland compositors have no
/// focus path - see docs/window-management.md.
enum Compositor {
    Kde,
    X11,
    Unsupported,
}

fn detect() -> Compositor {
    // KDE Plasma: XDG_CURRENT_DESKTOP contains "KDE" or KDE_FULL_SESSION is set.
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    if desktop.to_ascii_uppercase().contains("KDE") || std::env::var("KDE_FULL_SESSION").is_ok() {
        return Compositor::Kde;
    }
    if std::env::var("WAYLAND_DISPLAY").is_ok() {
        return Compositor::Unsupported;
    }
    Compositor::X11
}

// ── KDE / KWin helpers ──────────────────────────────────────────────────────

/// Qt 6's `qdbus` is installed under a different name on nearly every
/// distro: `qdbus6` (Arch, Debian 13, openSUSE), `qdbus-qt6` (Fedora), or
/// only inside the Qt libexec dir (Ubuntu 24.04 ships no wrapper on `$PATH`).
/// Plain `qdbus` is the Qt 5 tool, which still drives Plasma 5's KWin.
const QDBUS_CANDIDATES: &[&str] = &[
    "qdbus6",
    "qdbus-qt6",
    "/usr/lib/qt6/bin/qdbus",
    "/usr/lib64/qt6/bin/qdbus",
    "qdbus",
];

fn pick_qdbus(exists: impl Fn(&str) -> bool) -> Option<&'static str> {
    QDBUS_CANDIDATES.iter().copied().find(|c| exists(c))
}

/// Only a hit is cached, so installing qt6-tools while the launcher runs
/// takes effect on the next focus request instead of the next restart.
fn qdbus() -> Option<&'static str> {
    static FOUND: OnceLock<&'static str> = OnceLock::new();
    if let Some(found) = FOUND.get() {
        return Some(found);
    }
    let found = pick_qdbus(|c| run_helper(c, &["--version"]).is_some())?;
    log::info!("kwin: using {found} for KWin scripting");
    Some(FOUND.get_or_init(|| found))
}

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
    let Some(qdbus) = qdbus() else {
        log::warn!(
            "kwin: no qdbus binary found (tried {}); install qt6-tools / qdbus-qt6 / qt6-qttools",
            QDBUS_CANDIDATES.join(", ")
        );
        return;
    };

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
        Compositor::Unsupported => warn_unsupported(),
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
/// We scan the full descendant tree so we try every candidate, and `others`:
/// processes of the game that left the tree.
pub(crate) fn focus_process(root_pid: u32, others: &[u32]) {
    let mut candidates = crate::proc::all_descendants(&crate::proc::LinuxProcSource, root_pid);
    for pid in others {
        if !candidates.contains(pid) {
            candidates.push(*pid);
        }
    }
    log::info!(
        "focus_process: root={} candidates={:?} compositor={}",
        root_pid,
        candidates,
        compositor_name()
    );

    match detect() {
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
        Compositor::Unsupported => warn_unsupported(),
    }
}

fn warn_unsupported() {
    log::warn!(
        "window focus: unsupported Wayland compositor (XDG_CURRENT_DESKTOP={:?}); \
         only KDE Plasma and X11 are supported, so the in-game menu may stay behind the game",
        std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default()
    );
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
        Compositor::Kde => "KDE",
        Compositor::X11 => "X11",
        Compositor::Unsupported => "Unsupported",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serial_test::serial;

    fn clear_compositor_env() {
        std::env::remove_var("XDG_CURRENT_DESKTOP");
        std::env::remove_var("KDE_FULL_SESSION");
        std::env::remove_var("WAYLAND_DISPLAY");
    }

    // UNIT-R-17: env-fixture matrix for compositor detection. Tests touch
    // process-global env vars and must therefore run serially.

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
    fn detect_kde_wayland_session() {
        clear_compositor_env();
        std::env::set_var("XDG_CURRENT_DESKTOP", "KDE");
        std::env::set_var("WAYLAND_DISPLAY", "wayland-0");
        assert_eq!(compositor_name(), "KDE");
        clear_compositor_env();
    }

    #[test]
    #[serial]
    fn detect_other_wayland_compositors_as_unsupported() {
        clear_compositor_env();
        std::env::set_var("WAYLAND_DISPLAY", "wayland-1");
        for desktop in ["Hyprland", "sway", "niri", "GNOME", ""] {
            std::env::set_var("XDG_CURRENT_DESKTOP", desktop);
            assert_eq!(
                compositor_name(),
                "Unsupported",
                "XDG_CURRENT_DESKTOP={desktop}"
            );
        }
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
    fn detect_x11_window_manager_without_wayland() {
        clear_compositor_env();
        std::env::set_var("XDG_CURRENT_DESKTOP", "XFCE");
        assert_eq!(compositor_name(), "X11");
        clear_compositor_env();
    }

    #[test]
    fn pick_qdbus_prefers_qdbus6() {
        assert_eq!(pick_qdbus(|_| true), Some("qdbus6"));
    }

    // Regression: only qdbus6 and qdbus were tried, so KWin focus silently
    // failed on Fedora (qdbus-qt6) and Ubuntu 24.04 (no wrapper on $PATH).
    #[test]
    fn pick_qdbus_finds_the_fedora_name() {
        assert_eq!(pick_qdbus(|c| c == "qdbus-qt6"), Some("qdbus-qt6"));
    }

    #[test]
    fn pick_qdbus_finds_the_ubuntu_libexec_binary() {
        assert_eq!(
            pick_qdbus(|c| c == "/usr/lib/qt6/bin/qdbus" || c == "qdbus"),
            Some("/usr/lib/qt6/bin/qdbus")
        );
    }

    #[test]
    fn pick_qdbus_falls_back_to_qt5_and_then_none() {
        assert_eq!(pick_qdbus(|c| c == "qdbus"), Some("qdbus"));
        assert_eq!(pick_qdbus(|_| false), None);
    }
}
