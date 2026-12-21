// SPDX-License-Identifier: GPL-3.0-or-later
//! Restarts the launcher when its page dies or stops responding.
//!
//! The whole UI lives in one WebKit web process. When that process crashes,
//! is killed for using too much memory or hangs, the window keeps showing its
//! last frame - a slide of the idle slideshow, typically, since that is what
//! a cabinet shows most of the day - and no input does anything, while this
//! process (controller thread, MQTT, remote management) carries on as if all
//! were well. Nothing in WebKitGTK or Tauri brings the page back on its own.
//!
//! Two signals are watched:
//!
//! - WebKit's `web-process-terminated` (crash, memory limit);
//! - a heartbeat: the page calls `ui_heartbeat` every few seconds, which
//!   proves its event loop and the IPC round-trip through this process's main
//!   thread both work. Silence for [`STALL_AFTER`] is a hang.
//!
//! Either one restarts the launcher, the same way MQTT `cmd/restart` does,
//! and logs an error (reported to the platform as a launcher incident).
//! Nothing happens while a game is launched or runs, or a `cmd/open_url` page
//! is open: the launcher is behind another window then, where WebKit may slow
//! its timers, and a restart would lose track of the game. A termination seen
//! meanwhile is acted on as soon as the game is over.
//!
//! Cost: one atomic store per heartbeat and a thread that wakes every
//! [`TICK`]; every [`MEMORY_LOG_EVERY`] it also reads `/proc` once to log the
//! web process's memory, so a leak shows in the log files.

use crate::util::lock_or_recover;
use crate::AppState;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::Manager;

const TICK: Duration = Duration::from_secs(5);
/// The page beats every 5 s (`HEARTBEAT_MS` in App.tsx). WebKit can delay the
/// timers of a page it considers in the background, hence the wide margin.
const STALL_AFTER: Duration = Duration::from_secs(90);
/// How long the page gets to send its first heartbeat after the launcher
/// starts (a cold start on a slow disk, with the thumbnails still to make).
const BOOT_GRACE: Duration = Duration::from_secs(180);
/// A page that dies again right after every restart (a broken GPU driver)
/// must not restart the launcher forever: at most this many restarts…
const MAX_RESTARTS: usize = 3;
/// …within this long. After that the launcher stays as it is.
const RESTART_WINDOW: Duration = Duration::from_secs(30 * 60);
/// How long the regular restart gets before the process is replaced by force
/// (it goes through the main thread, which may be what is stuck).
const RESTART_TIMEOUT: Duration = Duration::from_secs(15);
const MEMORY_LOG_EVERY: Duration = Duration::from_secs(30 * 60);
const HISTORY_FILE: &str = "webview-restarts.txt";

fn epoch() -> Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

/// What the page and WebKit told us, shared with the watchdog thread.
#[derive(Default)]
pub struct WebviewHealth {
    /// Milliseconds since [`epoch`] of the last heartbeat, plus one; 0 for
    /// none yet.
    last_beat_ms: AtomicU64,
    /// Why the web process ended, until the watchdog has dealt with it.
    terminated: Mutex<Option<String>>,
}

impl WebviewHealth {
    pub fn beat(&self) {
        let ms = epoch().elapsed().as_millis() as u64;
        self.last_beat_ms.store(ms + 1, Ordering::Relaxed);
    }

    fn last_beat(&self) -> Option<Instant> {
        match self.last_beat_ms.load(Ordering::Relaxed) {
            0 => None,
            ms => Some(epoch() + Duration::from_millis(ms - 1)),
        }
    }

    fn set_terminated(&self, reason: String) {
        *lock_or_recover(&self.terminated) = Some(reason);
    }

    fn take_terminated(&self) -> Option<String> {
        lock_or_recover(&self.terminated).take()
    }
}

/// How long the page has been silent for too long, if it has.
///
/// `since` is when the watchdog started counting: the launcher's start, or
/// the last moment the page was allowed to be silent (a game was running).
fn stalled_for(now: Instant, since: Instant, last_beat: Option<Instant>) -> Option<Duration> {
    let (from, limit) = match last_beat {
        Some(beat) => (beat.max(since), STALL_AFTER),
        None => (since, BOOT_GRACE),
    };
    let silent = now.saturating_duration_since(from);
    (silent > limit).then_some(silent)
}

/// Unix seconds of the watchdog's earlier restarts that still count.
fn recent_restarts(history: &str, now_secs: u64) -> Vec<u64> {
    history
        .lines()
        .filter_map(|l| l.trim().parse::<u64>().ok())
        .filter(|at| *at <= now_secs && now_secs - at < RESTART_WINDOW.as_secs())
        .collect()
}

/// Records a restart in `<appdata>/webview-restarts.txt`, unless there were
/// too many already. The file is what survives the restart itself.
fn claim_restart(path: &Path, now_secs: u64) -> bool {
    let mut recent = recent_restarts(&std::fs::read_to_string(path).unwrap_or_default(), now_secs);
    if recent.len() >= MAX_RESTARTS {
        return false;
    }
    recent.push(now_secs);
    let text: String = recent.iter().map(|at| format!("{at}\n")).collect();
    if let Err(e) = std::fs::write(path, text) {
        log::warn!("webview: cannot write {}: {e}", path.display());
    }
    true
}

/// A WebKit process started by this launcher.
#[derive(Debug, PartialEq)]
struct WebkitChild {
    /// The page's own process, as opposed to WebKit's network process.
    web: bool,
    rss_kb: u64,
}

/// The WebKit processes started by `parent`, by pid.
fn webkit_children(parent: u32) -> Vec<(u32, WebkitChild)> {
    let Ok(proc) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    proc.flatten()
        .filter_map(|entry| {
            let pid = entry.file_name().to_str()?.parse::<u32>().ok()?;
            let status = std::fs::read_to_string(entry.path().join("status")).ok()?;
            Some((pid, webkit_child(&status, parent)?))
        })
        .collect()
}

/// Reads a `/proc/<pid>/status`; `None` unless it is a WebKit process of
/// `parent`.
fn webkit_child(status: &str, parent: u32) -> Option<WebkitChild> {
    let field = |key: &str| {
        status
            .lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix(':'))
            .map(str::trim)
    };
    // The kernel cuts `comm` at 15 characters: "WebKitWebProces",
    // "WebKitNetworkPr".
    let name = field("Name")?;
    if !name.starts_with("WebKit") || field("PPid")?.parse::<u32>().ok()? != parent {
        return None;
    }
    Some(WebkitChild {
        web: name.starts_with("WebKitWebProc"),
        rss_kb: field("VmRSS")
            .and_then(|v| v.split_whitespace().next()?.parse().ok())
            .unwrap_or(0),
    })
}

/// Resident memory, in MiB, of the page's web process.
fn web_process_memory_mb(parent: u32) -> Option<u64> {
    let web: Vec<u64> = webkit_children(parent)
        .into_iter()
        .filter(|(_, child)| child.web)
        .map(|(_, child)| child.rss_kb)
        .collect();
    (!web.is_empty()).then(|| web.iter().sum::<u64>() / 1024)
}

fn memory_note() -> String {
    match web_process_memory_mb(std::process::id()) {
        Some(mb) => format!(", web process memory {mb} MiB"),
        None => String::new(),
    }
}

/// Listens for the end of the page's web process.
pub fn watch_termination(window: &tauri::WebviewWindow, health: Arc<WebviewHealth>) {
    let attached = window.with_webview(move |webview| {
        use webkit2gtk::{WebProcessTerminationReason as Reason, WebViewExt};
        webview
            .inner()
            .connect_web_process_terminated(move |_, reason| {
                let why = match reason {
                    Reason::Crashed => "crashed".to_string(),
                    Reason::ExceededMemoryLimit => "used too much memory".to_string(),
                    Reason::TerminatedByApi => "was terminated".to_string(),
                    other => format!("ended ({other:?})"),
                };
                health.set_terminated(why);
            });
    });
    if let Err(e) = attached {
        log::warn!("webview: cannot watch the web process: {e}");
    }
}

pub fn spawn(app: tauri::AppHandle, health: Arc<WebviewHealth>, shutdown: Arc<AtomicBool>) {
    let spawned = std::thread::Builder::new()
        .name("webview-watchdog".into())
        .spawn(move || run(app, health, shutdown));
    if let Err(e) = spawned {
        log::warn!("webview: watchdog not started: {e}");
    }
}

fn run(app: tauri::AppHandle, health: Arc<WebviewHealth>, shutdown: Arc<AtomicBool>) {
    let history = app
        .path()
        .app_data_dir()
        .map(|dir| dir.join(HISTORY_FILE))
        .unwrap_or_else(|_| PathBuf::from(HISTORY_FILE));
    let mut since = Instant::now();
    let mut last_tick = since;
    let mut last_memory_log = since;
    let mut gave_up = false;

    loop {
        std::thread::sleep(TICK);
        if shutdown.load(Ordering::Relaxed) {
            return;
        }
        let now = Instant::now();
        // This thread itself was held up (the machine slept, the process was
        // stopped): the page's silence over that time means nothing.
        let held_up = now.duration_since(last_tick) > TICK * 3;
        last_tick = now;

        let behind_another_window = app
            .try_state::<AppState>()
            .is_some_and(|s| s.game_process.is_running_or_launching())
            || crate::browser::pid().is_some();
        if held_up || behind_another_window {
            since = now;
            continue;
        }

        if now.duration_since(last_memory_log) >= MEMORY_LOG_EVERY {
            last_memory_log = now;
            if let Some(mb) = web_process_memory_mb(std::process::id()) {
                log::info!("webview: web process memory {mb} MiB");
            }
        }

        let problem = match health.take_terminated() {
            Some(why) => Some(format!("the web process {why}")),
            // A window left behind an editor or stopped in a debugger is
            // normal in a dev build.
            None if cfg!(debug_assertions) => None,
            None => stalled_for(now, since, health.last_beat()).map(|silent| {
                format!(
                    "the page has not responded for {} s{}",
                    silent.as_secs(),
                    memory_note()
                )
            }),
        };
        let Some(problem) = problem else { continue };
        if gave_up {
            continue;
        }

        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if !claim_restart(&history, now_secs) {
            gave_up = true;
            log::error!(
                "webview: {problem}, and restarting the launcher {MAX_RESTARTS} times in \
                 {} minutes did not help - leaving it as it is",
                RESTART_WINDOW.as_secs() / 60
            );
            continue;
        }
        log::error!("webview: {problem} - restarting the launcher");
        restart(&app);
        return;
    }
}

fn restart(app: &tauri::AppHandle) {
    // A web process that hangs doesn't notice the launcher leaving: it would
    // stay behind with all its memory, one more for every restart.
    for (pid, _) in webkit_children(std::process::id()) {
        let _ = crate::util::signal_pid(pid, libc::SIGKILL);
    }
    match app.try_state::<AppState>() {
        Some(state) => state.effects.restart_launcher(),
        None => app.request_restart(),
    }
    // The regular restart ends the event loop on the main thread. If that
    // thread is what hangs, it never gets there.
    std::thread::sleep(RESTART_TIMEOUT);
    log::warn!("webview: the launcher did not restart - replacing the process");
    replace_process(app);
}

/// Starts the launcher again in place of this process. Unlike spawning a new
/// one, this keeps the pid, so the new instance isn't taken for a second
/// launcher, and needs nothing from the threads of this one.
fn replace_process(app: &tauri::AppHandle) {
    use std::os::unix::process::CommandExt;
    let binary = tauri::process::current_binary(&app.env())
        .or_else(|_| std::env::current_exe())
        .unwrap_or_else(|_| PathBuf::from("sidequest-launcher"));
    let err = std::process::Command::new(binary)
        .args(std::env::args_os().skip(1))
        .exec();
    log::warn!("webview: could not start the launcher again: {err}");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn a_page_that_keeps_beating_is_not_stalled() {
        let start = Instant::now();
        let now = start + secs(3600);
        assert_eq!(stalled_for(now, start, Some(now - secs(5))), None);
        assert_eq!(stalled_for(now, start, Some(now - STALL_AFTER)), None);
    }

    #[test]
    fn a_page_silent_for_too_long_is_stalled() {
        let start = Instant::now();
        let now = start + secs(3600);
        assert_eq!(
            stalled_for(now, start, Some(now - secs(200))),
            Some(secs(200))
        );
    }

    #[test]
    fn silence_while_a_game_ran_does_not_count() {
        let start = Instant::now();
        let now = start + secs(3600);
        // The last heartbeat is from before the game; the game ended 10 s ago.
        let since = now - secs(10);
        assert_eq!(stalled_for(now, since, Some(now - secs(1800))), None);
        let since = now - secs(91);
        assert_eq!(
            stalled_for(now, since, Some(now - secs(1800))),
            Some(secs(91))
        );
    }

    #[test]
    fn a_page_that_never_came_up_gets_the_boot_grace() {
        let start = Instant::now();
        assert_eq!(stalled_for(start + secs(120), start, None), None);
        assert_eq!(stalled_for(start + secs(181), start, None), Some(secs(181)));
    }

    #[test]
    fn only_restarts_within_the_window_count() {
        let now = 1_000_000;
        let history = format!(
            "{}\nnot a number\n{}\n{}\n",
            now - 3600,
            now - 600,
            now + 50
        );
        assert_eq!(recent_restarts(&history, now), vec![now - 600]);
    }

    #[test]
    fn restarts_are_refused_after_three_in_the_window() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(HISTORY_FILE);
        let now = 1_000_000;
        assert!(claim_restart(&path, now));
        assert!(claim_restart(&path, now + 100));
        assert!(claim_restart(&path, now + 200));
        assert!(!claim_restart(&path, now + 300));
        // The first one has left the window.
        assert!(claim_restart(&path, now + RESTART_WINDOW.as_secs() + 1));
    }

    #[test]
    fn only_webkit_processes_of_this_launcher_are_found() {
        let status = "Name:\tWebKitWebProces\nUmask:\t0022\nPPid:\t42\nVmRSS:\t  421000 kB\n";
        assert_eq!(
            webkit_child(status, 42),
            Some(WebkitChild {
                web: true,
                rss_kb: 421_000
            })
        );
        assert_eq!(webkit_child(status, 43), None);
        let network = status.replace("WebKitWebProces", "WebKitNetworkPr");
        assert_eq!(
            webkit_child(&network, 42),
            Some(WebkitChild {
                web: false,
                rss_kb: 421_000
            })
        );
        let other = status.replace("WebKitWebProces", "pcsx2-qt");
        assert_eq!(webkit_child(&other, 42), None);
    }

    #[test]
    fn heartbeats_are_remembered() {
        let health = WebviewHealth::default();
        assert_eq!(health.last_beat(), None);
        health.beat();
        let beat = health.last_beat().expect("a beat");
        assert!(beat <= Instant::now());
        assert_eq!(health.take_terminated(), None);
        health.set_terminated("crashed".into());
        assert_eq!(health.take_terminated().as_deref(), Some("crashed"));
        assert_eq!(health.take_terminated(), None);
    }
}
