// SPDX-License-Identifier: GPL-3.0-or-later
//! A web page shown full screen over the launcher (MQTT `cmd/open_url`),
//! until `cmd/close_url` takes it away: a schedule, a stream, a tournament
//! bracket.
//!
//! The page runs in Firefox's kiosk mode, in a profile of its own under the
//! app data directory: `--no-remote` with a dedicated profile makes it a
//! process of ours (a plain `firefox <url>` would hand the URL to whatever
//! Firefox already runs and exit), so closing it is ending that process.
//! While it is open the launcher is locked - controllers must not drive the
//! carousel hidden behind the page - and the foreground loop (lib.rs) keeps
//! the browser, not the launcher, in front.

use crate::mqtt_state::SharedLauncherState;
use crate::types::LockChangedPayload;
use crate::util::{lock_or_recover, sanitize_child_env};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::Emitter;

const MAX_URL_CHARS: usize = 2000;
/// How long Firefox gets to close its windows before it is killed.
const CLOSE_GRACE: Duration = Duration::from_secs(4);

/// Keeps a fresh profile from opening anything but the page: no welcome or
/// privacy-notice tabs, no default-browser question, no restored session.
const USER_JS: &str = r#"user_pref("browser.aboutwelcome.enabled", false);
user_pref("browser.shell.checkDefaultBrowser", false);
user_pref("browser.startup.homepage_override.mstone", "ignore");
user_pref("browser.sessionstore.resume_from_crash", false);
user_pref("browser.tabs.warnOnClose", false);
user_pref("datareporting.policy.dataSubmissionEnabled", false);
user_pref("datareporting.healthreport.uploadEnabled", false);
user_pref("toolkit.telemetry.reportingpolicy.firstRun", false);
user_pref("app.update.auto", false);
"#;

struct Session {
    pid: u32,
    /// Opening the page locked the launcher: closing it unlocks it again.
    locked_by_us: bool,
}

static CURRENT: Mutex<Option<Session>> = Mutex::new(None);

/// Pid of the browser showing a page right now (for the foreground loop,
/// which only release builds run).
#[cfg_attr(debug_assertions, allow(dead_code))]
pub fn pid() -> Option<u32> {
    lock_or_recover(&CURRENT).as_ref().map(|s| s.pid)
}

/// The page to open: an absolute http(s) URL. Anything else - `file:`,
/// `about:`, a command-line flag - is refused.
pub fn validate_url(raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("open_url needs a url".into());
    }
    if raw.chars().count() > MAX_URL_CHARS {
        return Err("the url is too long".into());
    }
    let url = url::Url::parse(raw).map_err(|e| format!("not a valid url: {e}"))?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err("only http and https urls can be opened".into());
    }
    Ok(url.into())
}

/// `{"url": "…"}` or the URL as plain text.
pub fn extract_url(payload: &[u8], parsed: &Option<serde_json::Value>) -> Option<String> {
    match parsed {
        Some(serde_json::Value::String(s)) => Some(s.clone()),
        Some(v) => v.get("url").and_then(|u| u.as_str()).map(String::from),
        None => std::str::from_utf8(payload).ok().map(String::from),
    }
}

/// Whether closing the page unlocks the launcher: when opening it is what locked
/// it. A page replacing another keeps the first one's claim on the lock.
fn claims_lock(was_locked: bool, previous: Option<&Session>) -> bool {
    !was_locked || previous.is_some_and(|p| p.locked_by_us)
}

fn give_up_lock(current: &mut Option<Session>) {
    if let Some(session) = current {
        session.locked_by_us = false;
    }
}

/// Somebody locks or unlocks the launcher while a page may be open: closing it
/// leaves the lock as they set it.
pub fn keep_lock() {
    give_up_lock(&mut lock_or_recover(&CURRENT));
}

fn set_lock(app: &tauri::AppHandle, shared: &SharedLauncherState, locked: bool) {
    shared.set_locked(locked);
    let _ = app.emit("lock_changed", LockChangedPayload { locked });
}

/// Ends what `open` set up once the browser is gone.
fn restore(app: &tauri::AppHandle, shared: &SharedLauncherState, session: &Session) {
    *lock_or_recover(&shared.browser_url) = None;
    if session.locked_by_us {
        set_lock(app, shared, false);
    }
    shared.trigger_publish();
    crate::window_utils::focus_launcher(app);
}

/// Opens `url` (already validated) full screen, replacing the page on screen.
pub fn open(
    app: &tauri::AppHandle,
    shared: &Arc<SharedLauncherState>,
    app_data_dir: &Path,
    url: &str,
) -> Result<(), String> {
    let previous = lock_or_recover(&CURRENT).take();
    let was_locked = *lock_or_recover(&shared.locked);
    let locked_by_us = claims_lock(was_locked, previous.as_ref());
    if let Some(p) = &previous {
        terminate(p.pid);
    }

    let profile = app_data_dir.join("browser-profile");
    std::fs::create_dir_all(&profile).map_err(|e| format!("{}: {e}", profile.display()))?;
    if let Err(e) = std::fs::write(profile.join("user.js"), USER_JS) {
        log::warn!("browser: cannot write the profile's preferences: {e}");
    }
    let mut firefox = Command::new("firefox");
    sanitize_child_env(&mut firefox);
    let spawned = firefox
        .arg("--kiosk")
        .arg("--no-remote")
        .arg("--profile")
        .arg(&profile)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(e) => {
            if let Some(p) = &previous {
                restore(app, shared, p);
            }
            return Err(format!("cannot start firefox: {e}"));
        }
    };
    let pid = child.id();
    log::info!("browser: showing {url} (pid {pid})");
    *lock_or_recover(&CURRENT) = Some(Session { pid, locked_by_us });
    *lock_or_recover(&shared.browser_url) = Some(url.to_string());
    if !was_locked {
        set_lock(app, shared, true);
    }
    shared.trigger_publish();

    // Firefox ending by itself (crashed, closed with a keyboard) is a close.
    let (app, shared) = (app.clone(), Arc::clone(shared));
    let watcher = std::thread::Builder::new()
        .name("browser".into())
        .spawn(move || {
            let _ = child.wait();
            let ended = {
                let mut current = lock_or_recover(&CURRENT);
                match current.as_ref() {
                    Some(s) if s.pid == pid => current.take(),
                    _ => None,
                }
            };
            if let Some(session) = ended {
                log::info!("browser: the page was closed on the station");
                restore(&app, &shared, &session);
            }
        });
    if let Err(e) = watcher {
        log::warn!("browser: cannot watch firefox: {e}");
    }
    Ok(())
}

/// Closes the page; `false` when none was open.
pub fn close(app: &tauri::AppHandle, shared: &SharedLauncherState) -> bool {
    let Some(session) = lock_or_recover(&CURRENT).take() else {
        return false;
    };
    log::info!("browser: closing the page");
    terminate(session.pid);
    restore(app, shared, &session);
    true
}

/// Asks the browser to quit, and kills it if it hasn't after a moment.
fn terminate(pid: u32) {
    let pid = pid as libc::pid_t;
    // SAFETY: plain kill(2) of a child this process started; its watcher
    // thread reaps it.
    unsafe {
        libc::kill(pid, libc::SIGTERM);
    }
    let _ = std::thread::Builder::new()
        .name("browser-kill".into())
        .spawn(move || {
            std::thread::sleep(CLOSE_GRACE);
            // Still our child unless the watcher reaped it meanwhile, in
            // which case the pid is gone and this fails harmlessly.
            // SAFETY: as above.
            unsafe {
                libc::kill(pid, libc::SIGKILL);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_urls_are_opened() {
        assert_eq!(
            validate_url(" https://side-quest.bar/events?x=1 ").unwrap(),
            "https://side-quest.bar/events?x=1"
        );
        assert!(validate_url("http://192.168.1.10:8080/").is_ok());
        for bad in [
            "",
            "side-quest.bar",
            "file:///etc/passwd",
            "about:config",
            "javascript:alert(1)",
            "--profile /tmp/x",
            "https://",
        ] {
            assert!(validate_url(bad).is_err(), "{bad}");
        }
        assert!(validate_url(&format!("https://a.example/{}", "x".repeat(2000))).is_err());
    }

    // `open_url`, `locked/set ON`, `close_url`: the launcher was unlocked.
    #[test]
    fn closing_the_page_keeps_a_lock_somebody_asked_for() {
        assert!(!claims_lock(true, None));
        assert!(claims_lock(false, None));
        let mut current = Some(Session {
            pid: 1,
            locked_by_us: true,
        });
        // The page that takes its place unlocks the launcher in its stead.
        assert!(claims_lock(true, current.as_ref()));

        give_up_lock(&mut current);
        assert!(!current.as_ref().unwrap().locked_by_us);
        assert!(!claims_lock(true, current.as_ref()));
        // Unlocked by hand meanwhile: the next page locks it again.
        assert!(claims_lock(false, current.as_ref()));
    }

    #[test]
    fn the_url_comes_as_json_or_plain_text() {
        let parsed = |s: &str| serde_json::from_str::<serde_json::Value>(s).ok();
        let get = |s: &str| extract_url(s.as_bytes(), &parsed(s));
        assert_eq!(
            get(r#"{"url":"https://a.example","requestId":"r"}"#).as_deref(),
            Some("https://a.example")
        );
        assert_eq!(
            get("https://a.example").as_deref(),
            Some("https://a.example")
        );
        assert_eq!(
            get(r#""https://a.example""#).as_deref(),
            Some("https://a.example")
        );
        assert_eq!(get(r#"{"requestId":"r"}"#), None);
    }
}
