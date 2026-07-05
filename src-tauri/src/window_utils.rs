// SPDX-License-Identifier: GPL-3.0-or-later
use tauri::Manager;

const LAUNCHER_TITLE: &str = "SideLauncher";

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

/// Returns the Hyprland instance signature, checking the env var first and
/// then scanning /tmp/hypr/ (Hyprland's IPC socket directory) as a fallback.
fn hyprland_sig() -> Option<String> {
    if let Ok(sig) = std::env::var("HYPRLAND_INSTANCE_SIGNATURE") {
        if !sig.is_empty() {
            return Some(sig);
        }
    }
    for entry in std::fs::read_dir("/tmp/hypr").ok()?.flatten() {
        if entry.file_type().ok()?.is_dir() {
            return entry.file_name().into_string().ok();
        }
    }
    None
}

/// Runs hyprctl, always passing `-i <sig>` so it works without the env var.
fn hyprctl(args: &[&str]) {
    let mut cmd = std::process::Command::new("hyprctl");
    if let Some(sig) = hyprland_sig() {
        cmd.arg("-i").arg(sig);
    }
    let status = cmd
        .args(args)
        .output()
        .map(|o| o.status.to_string())
        .unwrap_or_else(|e| e.to_string());
    log::info!("hyprctl {} → {}", args.join(" "), status);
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
    let qdbus = if std::process::Command::new("qdbus6")
        .arg("--version")
        .output()
        .is_ok()
    {
        "qdbus6"
    } else {
        "qdbus"
    };

    // Evict any stale script with the same name before loading.
    let _ = std::process::Command::new(qdbus)
        .args([
            "org.kde.KWin",
            "/Scripting",
            "org.kde.kwin.Scripting.unloadScript",
            &script_name,
        ])
        .output();

    let load = std::process::Command::new(qdbus)
        .args([
            "org.kde.KWin",
            "/Scripting",
            "org.kde.kwin.Scripting.loadScript",
            &tmp,
            &script_name,
        ])
        .output();

    match load {
        Err(e) => log::warn!("kwin loadScript failed: {e}"),
        Ok(out) => {
            let id_str = String::from_utf8_lossy(&out.stdout).trim().to_string();
            log::info!("kwin loadScript → {id_str:?}");
            // KDE 6 removed per-script run(); scripts are started via the
            // global start() call on /Scripting.  KDE 5 exposed a run() method
            // on /Scripting/{id} - we skip that and always use start() which
            // works on both generations.
            let start = std::process::Command::new(qdbus)
                .args(["org.kde.KWin", "/Scripting", "org.kde.kwin.Scripting.start"])
                .output();
            log::info!(
                "kwin start() → {}",
                start
                    .map(|o| o.status.to_string())
                    .unwrap_or_else(|e| e.to_string())
            );
            std::thread::sleep(std::time::Duration::from_millis(100));
            let _ = std::process::Command::new(qdbus)
                .args([
                    "org.kde.KWin",
                    "/Scripting",
                    "org.kde.kwin.Scripting.unloadScript",
                    &script_name,
                ])
                .output();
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
        Compositor::Sway => {
            let _ = std::process::Command::new("swaymsg")
                .arg(format!("[title=\"{LAUNCHER_TITLE}\"] focus"))
                .output();
        }
        Compositor::Kde => {
            // KWin scripting via qdbus6 (native Wayland path).
            kwin_focus_title(LAUNCHER_TITLE);
            // xdotool / wmctrl work if the launcher is running via XWayland.
            // These are silent no-ops if the window isn't found on the X11 side.
            xdotool_focus(std::process::id(), true);
            let _ = std::process::Command::new("wmctrl")
                .args(["-a", LAUNCHER_TITLE])
                .output();
        }
        Compositor::X11 => {
            xdotool_focus(std::process::id(), true);
        }
        Compositor::WaylandUnknown => {
            // Best-effort: try both xdotool (XWayland) and swaymsg.
            xdotool_focus(std::process::id(), true);
            let _ = std::process::Command::new("swaymsg")
                .arg(format!("[title=\"{LAUNCHER_TITLE}\"] focus"))
                .output();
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
                let _ = std::process::Command::new("swaymsg")
                    .arg(format!("[pid={pid}] focus"))
                    .output();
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
                let _ = std::process::Command::new("swaymsg")
                    .arg(format!("[pid={pid}] focus"))
                    .output();
            }
        }
    }
}

fn xdotool_focus(pid: u32, sync: bool) {
    let pid_str = pid.to_string();
    let mut cmd = std::process::Command::new("xdotool");
    cmd.args(["search", "--pid", &pid_str, "windowactivate"]);
    if sync {
        cmd.arg("--sync");
    }
    // `--sync` blocks until the WM actually activates the window, which an
    // FSP-restricted or wedged WM can refuse forever - and this runs on
    // Tauri command handlers and the MQTT thread. Bound the wait: past the
    // deadline the activation request has already been sent, so reaping the
    // waiter loses nothing.
    let mut child = match cmd
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(_) => return,
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            Ok(None) => {
                log::warn!("xdotool windowactivate for pid {pid} still running after 2s - killing");
                let _ = child.kill();
                let _ = child.wait();
                return;
            }
            Err(e) => {
                log::warn!("xdotool windowactivate for pid {pid}: wait failed: {e}");
                let _ = child.kill();
                let _ = child.wait();
                return;
            }
        }
    }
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
