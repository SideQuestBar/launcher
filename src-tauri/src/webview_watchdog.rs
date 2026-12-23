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
//! and logs an error (reported to the platform as a launcher incident) with
//! what is known about the page's last minutes (`webview_report.rs`).
//! Nothing happens while a game is launched or played, or a `cmd/open_url` page
//! is open: the launcher is behind another window then, where WebKit may slow
//! its timers, and a restart closes the game. A termination seen meanwhile is
//! acted on once the game is over or the launcher is back in front of it: the
//! in-game menu, the idle prompt and the way out of a lock are all in the page.
//!
//! A third restart is preventive and not an error: some NVIDIA drivers leave
//! a file open in the web process for many of the frames it draws
//! (`webview_report.rs` raises its limit, which only buys time). Past
//! [`TOO_MANY_FILES`], the launcher restarts during the idle slideshow, when
//! nobody is there to notice.
//!
//! Cost: one atomic store per heartbeat and a thread that wakes every
//! [`TICK`], measures the web process every 15 s (`webview_report.rs`) and
//! logs its memory every [`MEMORY_LOG_EVERY`], so a leak shows in the log
//! files.

use crate::mqtt_state::SharedLauncherState;
use crate::remote::incidents::{self, Details};
use crate::types::LauncherStatus;
use crate::util::lock_or_recover;
use crate::webview_report::{self, Recorder};
use crate::AppState;
use std::collections::VecDeque;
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
/// …within this long. After that the launcher stays as it is for as long.
const RESTART_WINDOW: Duration = Duration::from_secs(30 * 60);
/// How long the regular restart gets before the process is replaced by force
/// (it goes through the main thread, which may be what is stuck).
const RESTART_TIMEOUT: Duration = crate::effects::WIND_DOWN.saturating_add(Duration::from_secs(15));
const MEMORY_LOG_EVERY: Duration = Duration::from_secs(30 * 60);
/// Open files of the web process from which it is replaced at the next
/// occasion. A healthy one has 60 to 160.
const TOO_MANY_FILES: u32 = 20_000;
/// How `describeActivity` (`src/lib/uiActivity.ts`) begins while the idle
/// slideshow runs.
const SLIDESHOW: &str = "slideshow:";
const HISTORY_FILE: &str = "webview-restarts.txt";
/// How many changes of what is on screen are remembered.
const ACTIVITY_LEN: usize = 20;
const MAX_ACTIVITY_CHARS: usize = 200;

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
    /// How the web process ended, until the watchdog has dealt with it.
    terminated: Mutex<Option<Termination>>,
    /// What was on screen, as the page describes it, and since when.
    activity: Mutex<VecDeque<(Instant, String)>>,
}

#[derive(Debug, Clone, PartialEq)]
struct Termination {
    why: String,
    at: Instant,
    time: SystemTime,
}

impl WebviewHealth {
    pub fn beat(&self) {
        let ms = epoch().elapsed().as_millis() as u64;
        self.last_beat_ms.store(ms + 1, Ordering::Relaxed);
    }

    /// What the page shows now. Only changes are kept.
    pub fn note_activity(&self, what: &str) {
        let what: String = what.chars().take(MAX_ACTIVITY_CHARS).collect();
        let mut activity = lock_or_recover(&self.activity);
        if activity.back().is_some_and(|(_, last)| *last == what) {
            return;
        }
        if activity.len() == ACTIVITY_LEN {
            activity.pop_front();
        }
        activity.push_back((Instant::now(), what));
    }

    fn activity(&self) -> Vec<(Instant, String)> {
        lock_or_recover(&self.activity).iter().cloned().collect()
    }

    fn last_beat(&self) -> Option<Instant> {
        match self.last_beat_ms.load(Ordering::Relaxed) {
            0 => None,
            ms => Some(epoch() + Duration::from_millis(ms - 1)),
        }
    }

    fn set_terminated(&self, why: String) {
        *lock_or_recover(&self.terminated) = Some(Termination {
            why,
            at: Instant::now(),
            time: SystemTime::now(),
        });
    }

    fn take_terminated(&self) -> Option<Termination> {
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

/// Whether another window is in front of the launcher. During a game it is the
/// game's, except while the game is frozen behind the in-game menu, the idle
/// prompt or a lock: without the page nobody gets out of those.
fn behind_another_window(game: bool, status: &LauncherStatus, web_page: bool) -> bool {
    web_page || (game && *status != LauncherStatus::Overlay)
}

/// Whether to replace a web process that has leaked too many files now.
fn should_refresh(open_files: Option<u32>, on_screen: Option<&str>) -> bool {
    open_files.is_some_and(|n| n >= TOO_MANY_FILES)
        && on_screen.is_some_and(|s| s.starts_with(SLIDESHOW))
}

/// Unix seconds of the watchdog's earlier restarts that still count.
fn recent_restarts(history: &str, now_secs: u64) -> Vec<u64> {
    history
        .lines()
        .filter_map(|l| l.trim().parse::<u64>().ok())
        .filter(|at| *at <= now_secs && now_secs - at < RESTART_WINDOW.as_secs())
        .collect()
}

/// Where the restarts are counted: something that survives the restart itself.
/// Preferably in memory (`$XDG_RUNTIME_DIR`), where a full disk is no obstacle.
fn history_file(app_data: &Path, runtime_dir: Option<PathBuf>) -> PathBuf {
    match runtime_dir.filter(|dir| dir.is_absolute() && dir.is_dir()) {
        Some(dir) => dir.join(format!("sidequest-launcher-{HISTORY_FILE}")),
        None => app_data.join(HISTORY_FILE),
    }
}

/// Whether the watchdog, which gave up at `gave_up`, still leaves the page
/// alone.
fn has_given_up(gave_up: Option<Instant>, now: Instant) -> bool {
    gave_up.is_some_and(|at| now.duration_since(at) < RESTART_WINDOW)
}

/// Whether a restart would lift a lock or a restriction.
fn restricted(shared: &SharedLauncherState) -> bool {
    *lock_or_recover(&shared.locked)
        || lock_or_recover(&shared.only_game_id).is_some()
        || lock_or_recover(&shared.locked_category_id).is_some()
}

/// Records a restart in the file at `path`, unless there were too many already.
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
    let app_data = app
        .path()
        .app_data_dir()
        .unwrap_or_else(|_| PathBuf::from("."));
    let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    let history = history_file(&app_data, runtime_dir);
    webview_report::follow_up(&app_data, Arc::clone(&shutdown));
    let mut recorder = Recorder::new();
    let mut since = Instant::now();
    let mut last_tick = since;
    let mut last_memory_log = since;
    let mut gave_up = None;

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

        let behind = app.try_state::<AppState>().is_some_and(|s| {
            behind_another_window(
                s.game_process.is_running_or_launching(),
                &s.shared.status_snapshot(),
                crate::browser::pid().is_some(),
            )
        });
        recorder.tick(now, behind);
        if held_up || behind {
            since = now;
            continue;
        }

        if now.duration_since(last_memory_log) >= MEMORY_LOG_EVERY {
            last_memory_log = now;
            if let Some(mb) = recorder.memory_mb() {
                log::info!("webview: web process memory {mb} MiB");
            }
        }

        let terminated = health.take_terminated();
        let problem = match &terminated {
            Some(end) => Some(format!("the web process {}", end.why)),
            // A window left behind an editor or stopped in a debugger is
            // normal in a dev build.
            None if cfg!(debug_assertions) => None,
            None => stalled_for(now, since, health.last_beat())
                .map(|silent| format!("the page has not responded for {} s", silent.as_secs())),
        };
        let Some(problem) = problem else {
            let activity = health.activity();
            let on_screen = activity.last().map(|(_, what)| what.as_str());
            if should_refresh(recorder.open_files(), on_screen) && can_restart_unnoticed(&app) {
                log::warn!(
                    "webview: the web process has {} files open - restarting the launcher while \
                     nobody plays",
                    recorder.open_files().unwrap_or(0)
                );
                restart(&app);
                return;
            }
            continue;
        };
        if has_given_up(gave_up, now) {
            continue;
        }

        let ended_at = terminated.as_ref().map_or(now, |end| end.at);
        let ran = recorder.age_at(ended_at);
        let details = Details {
            duration_secs: ran.map(|d| d.as_secs()),
            output: recorder.describe(ended_at, &health.activity()),
            ..Details::default()
        };
        if let Some(end) = &terminated {
            webview_report::note_crash(&app_data, recorder.pid(), end.time, ran);
        }

        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if !claim_restart(&history, now_secs) {
            gave_up = Some(now);
            incidents::log_error(
                module_path!(),
                &format!(
                    "webview: {problem}, and restarting the launcher {MAX_RESTARTS} times in \
                     {} minutes did not help - leaving it as it is for now",
                    RESTART_WINDOW.as_secs() / 60
                ),
                details,
            );
            // No next launcher to do it.
            webview_report::follow_up(&app_data, Arc::clone(&shutdown));
            continue;
        }
        incidents::log_error(
            module_path!(),
            &format!("webview: {problem} - restarting the launcher"),
            details,
        );
        restart(&app);
        return;
    }
}

/// Whether a restart nobody asked for would undo nothing: a game would be
/// closed, a lock or a restriction to one game or category would be lifted, and
/// a new version that is being downloaded or installed would be cut off.
fn can_restart_unnoticed(app: &tauri::AppHandle) -> bool {
    app.try_state::<AppState>().is_some_and(|s| {
        !s.game_process.is_running_or_launching()
            && !restricted(&s.shared)
            && s.launcher_updates.report().activity == crate::updater::Activity::Idle
    })
}

fn restart(app: &tauri::AppHandle) {
    // A web process that hangs doesn't notice the launcher leaving: it would
    // stay behind with all its memory, one more for every restart.
    for (pid, _) in webview_report::webkit_children(std::process::id()) {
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
    crate::util::keep_open_files_private();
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

    // A page that had died during the game was left alone until its end, which
    // never came: Guide froze the game behind a dead picture.
    #[test]
    fn the_page_has_to_respond_while_a_game_waits_behind_it() {
        use LauncherStatus::{Exiting, Launching, Menu, Overlay, Playing};
        for status in [Launching, Playing, Exiting] {
            assert!(behind_another_window(true, &status, false), "{status:?}");
        }
        assert!(!behind_another_window(true, &Overlay, false));
        assert!(!behind_another_window(false, &Menu, false));
        assert!(behind_another_window(false, &Menu, true));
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

    // On a full disk they were not counted, so a page that dies at every start
    // restarted the launcher without end.
    #[test]
    fn restarts_are_counted_in_memory_that_outlives_the_launcher() {
        let app_data = Path::new("/home/station/.local/share/launcher");
        let run = tempfile::tempdir().unwrap();
        assert_eq!(
            history_file(app_data, Some(run.path().into())),
            run.path().join("sidequest-launcher-webview-restarts.txt")
        );
        let gone = run.path().join("gone");
        for none in [None, Some(gone), Some(PathBuf::new())] {
            assert_eq!(history_file(app_data, none), app_data.join(HISTORY_FILE));
        }
    }

    // A page that hung, recovered and died days later was neither restarted nor
    // reported.
    #[test]
    fn giving_up_ends_with_the_restart_window() {
        let gave_up = Instant::now();
        assert!(has_given_up(Some(gave_up), gave_up + secs(60)));
        assert!(!has_given_up(Some(gave_up), gave_up + RESTART_WINDOW));
        assert!(!has_given_up(None, gave_up));
    }

    // Restarting lifts all three, and the slideshow it waits for also runs with
    // a locked category.
    #[test]
    fn a_restricted_launcher_is_not_restarted_unnoticed() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let shared = SharedLauncherState::new(tx);
        assert!(!restricted(&shared));
        *shared.locked_category_id.lock().unwrap() = Some("arcade".into());
        assert!(restricted(&shared));
        *shared.locked_category_id.lock().unwrap() = None;
        *shared.only_game_id.lock().unwrap() = Some("celeste".into());
        assert!(restricted(&shared));
        *shared.only_game_id.lock().unwrap() = None;
        shared.set_locked(true);
        assert!(restricted(&shared));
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
        assert_eq!(health.take_terminated().unwrap().why, "crashed");
        assert_eq!(health.take_terminated(), None);
    }

    #[test]
    fn a_leaking_web_process_is_replaced_during_the_slideshow_only() {
        let slide = Some("slideshow: gta3 (1.jpg)");
        assert!(should_refresh(Some(TOO_MANY_FILES), slide));
        assert!(!should_refresh(Some(TOO_MANY_FILES - 1), slide));
        assert!(!should_refresh(None, slide));
        for busy in [None, Some("main: gta3, category ps2")] {
            assert!(!should_refresh(Some(TOO_MANY_FILES), busy));
        }
    }

    #[test]
    fn only_changes_of_what_is_on_screen_are_kept() {
        let health = WebviewHealth::default();
        health.note_activity("main: celeste");
        health.note_activity("main: celeste");
        assert_eq!(health.activity().len(), 1);
        for i in 0..ACTIVITY_LEN {
            health.note_activity(&format!("slideshow: game{i}"));
        }
        let activity = health.activity();
        assert_eq!(activity.len(), ACTIVITY_LEN);
        assert_eq!(activity[0].1, "slideshow: game0");
        health.note_activity(&"x".repeat(MAX_ACTIVITY_CHARS * 2));
        let last = health.activity().pop().unwrap().1;
        assert_eq!(last.len(), MAX_ACTIVITY_CHARS);
    }
}
