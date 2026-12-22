// SPDX-License-Identifier: GPL-3.0-or-later
//! Things that went wrong on the station, for the platform (`POST /incidents`):
//! a game that couldn't be launched, crashed, exited with an error code or
//! closed right after starting, and the launcher's own errors and panics.
//!
//! An incident is appended to `<appdata>/remote/incidents.jsonl` where it
//! happens (one fsynced write, never the network) and uploaded by the remote
//! thread like game sessions. Nothing here runs while all is well: the only
//! standing cost is the last few output lines kept per running game
//! ([`OutputTail`]).
//!
//! Launcher errors are every `log::error!` record (backend and frontend),
//! taken from the logger by [`log_target`]; [`log_error`] logs one whose
//! incident carries more than its message. Code on that path must not log at
//! error level itself.

use super::outbox::{JsonlOutbox, OutboxRecord};
use crate::util::lock_or_recover;
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Server-side cap on one `POST /incidents`.
pub const MAX_BATCH: usize = 100;
/// Server-side bounds of a record.
const MAX_MESSAGE_CHARS: usize = 2000;
const MAX_SOURCE_CHARS: usize = 200;
pub const MAX_OUTPUT_LINES: usize = 40;
const MAX_LINE_CHARS: usize = 300;
/// With the platform out of reach for long, further incidents are dropped
/// rather than filling the disk.
const MAX_QUEUED: usize = 500;
/// A game that stops by itself this soon after starting never really ran.
pub const EARLY_EXIT_SECS: u64 = 10;
/// The same launcher error is reported once per this long…
const SAME_ERROR_EVERY: Duration = Duration::from_secs(10 * 60);
/// …and at most this many launcher errors an hour, so a logging loop can't
/// flood the disk or the platform.
const MAX_ERRORS_PER_HOUR: usize = 20;
/// Launcher errors logged before remote management started (config and
/// library loading) wait here.
const MAX_EARLY_ERRORS: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IncidentKind {
    /// The launcher couldn't start the game.
    LaunchFailed,
    /// The game was killed by a signal nobody on the station asked for.
    GameCrashed,
    /// The game exited with a non-zero code.
    GameExitError,
    /// The game closed by itself within [`EARLY_EXIT_SECS`] of starting.
    GameEarlyExit,
    LauncherError,
    LauncherPanic,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IncidentRecord {
    pub id: String,
    pub kind: IncidentKind,
    pub at: String,
    pub game_id: Option<String>,
    /// 1-based, like MQTT `launch_game`.
    pub launch_option: Option<u32>,
    /// Applied deployment revision, like a game session's.
    pub revision: Option<String>,
    pub message: String,
    pub exit_code: Option<i32>,
    /// `SIGSEGV`, `SIGKILL`, …
    pub signal: Option<String>,
    /// How long the game had been running.
    pub duration_secs: Option<u64>,
    /// The last lines the game wrote to stdout / stderr; what is known about
    /// a launcher error that comes with details ([`log_error`]).
    #[serde(default)]
    pub output: Vec<String>,
    /// Launcher errors: the log target (module) that reported it.
    pub source: Option<String>,
    pub launcher_version: String,
}

impl OutboxRecord for IncidentRecord {
    fn record_id(&self) -> &str {
        &self.id
    }
}

pub type Outbox = JsonlOutbox<IncidentRecord>;

fn truncate_chars(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// The last lines a running game wrote, shared by its stdout and stderr
/// readers. Bounded: [`MAX_OUTPUT_LINES`] lines of [`MAX_LINE_CHARS`].
#[derive(Clone, Default)]
pub struct OutputTail(Arc<Mutex<VecDeque<String>>>);

impl OutputTail {
    pub fn push(&self, line: &str) {
        if line.trim().is_empty() {
            return;
        }
        let mut lines = lock_or_recover(&self.0);
        if lines.len() == MAX_OUTPUT_LINES {
            lines.pop_front();
        }
        lines.push_back(truncate_chars(line, MAX_LINE_CHARS));
    }

    pub fn lines(&self) -> Vec<String> {
        lock_or_recover(&self.0).iter().cloned().collect()
    }
}

/// How a game session ended, as far as the launcher can tell. Steam games and
/// emulators aren't the launcher's children: no exit status for those.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GameExit {
    pub exit_code: Option<i32>,
    /// The signal that killed the game.
    pub signal: Option<i32>,
    /// The launcher stopped the game (Exit game, idle auto-close, MQTT).
    pub stop_requested: bool,
    pub duration_secs: u64,
}

impl GameExit {
    pub fn of(status: Option<std::process::ExitStatus>, stop_requested: bool) -> Self {
        use std::os::unix::process::ExitStatusExt;
        Self {
            exit_code: status.and_then(|s| s.code()),
            signal: status.and_then(|s| s.signal()),
            stop_requested,
            duration_secs: 0,
        }
    }
}

pub fn signal_name(signal: i32) -> String {
    match signal {
        libc::SIGHUP => "SIGHUP".into(),
        libc::SIGINT => "SIGINT".into(),
        libc::SIGQUIT => "SIGQUIT".into(),
        libc::SIGILL => "SIGILL".into(),
        libc::SIGTRAP => "SIGTRAP".into(),
        libc::SIGABRT => "SIGABRT".into(),
        libc::SIGBUS => "SIGBUS".into(),
        libc::SIGFPE => "SIGFPE".into(),
        libc::SIGKILL => "SIGKILL".into(),
        libc::SIGSEGV => "SIGSEGV".into(),
        libc::SIGPIPE => "SIGPIPE".into(),
        libc::SIGTERM => "SIGTERM".into(),
        libc::SIGSYS => "SIGSYS".into(),
        n => format!("signal {n}"),
    }
}

fn signal_meaning(signal: i32) -> &'static str {
    match signal {
        libc::SIGSEGV => " (invalid memory access)",
        libc::SIGABRT => " (the game aborted itself)",
        libc::SIGBUS => " (bad memory access)",
        libc::SIGILL => " (illegal instruction)",
        libc::SIGFPE => " (arithmetic error)",
        libc::SIGKILL => " (killed from outside - often the system running out of memory)",
        _ => "",
    }
}

/// Whether the way a game ended is worth reporting, and how.
pub fn classify_exit(exit: &GameExit) -> Option<(IncidentKind, String)> {
    if exit.stop_requested {
        return None;
    }
    if let Some(signal) = exit.signal {
        return Some((
            IncidentKind::GameCrashed,
            format!(
                "The game was killed by {}{}",
                signal_name(signal),
                signal_meaning(signal)
            ),
        ));
    }
    match exit.exit_code {
        Some(code) if code != 0 => Some((
            IncidentKind::GameExitError,
            format!("The game exited with code {code}"),
        )),
        _ if exit.duration_secs < EARLY_EXIT_SECS => Some((
            IncidentKind::GameEarlyExit,
            format!(
                "The game closed by itself {} s after starting",
                exit.duration_secs
            ),
        )),
        _ => None,
    }
}

/// Keeps repeated launcher errors from flooding the queue.
#[derive(Default)]
struct Limiter {
    /// Message → when it was last reported.
    seen: HashMap<String, Instant>,
    /// When the launcher errors of the last hour were reported.
    recent: VecDeque<Instant>,
}

impl Limiter {
    fn allow(&mut self, message: &str, now: Instant) -> bool {
        self.seen
            .retain(|_, at| now.duration_since(*at) < SAME_ERROR_EVERY);
        while self
            .recent
            .front()
            .is_some_and(|at| now.duration_since(*at) >= Duration::from_secs(3600))
        {
            self.recent.pop_front();
        }
        if self.seen.contains_key(message) || self.recent.len() >= MAX_ERRORS_PER_HOUR {
            return false;
        }
        self.seen.insert(message.to_string(), now);
        self.recent.push_back(now);
        true
    }
}

/// The station's incident queue.
pub struct Incidents {
    outbox: Arc<Outbox>,
    revision: Mutex<Option<String>>,
    limiter: Mutex<Limiter>,
    /// Wakes the uploader.
    notify: Box<dyn Fn() + Send + Sync>,
}

/// What an incident is about; the rest of the record is filled in by
/// [`Incidents::report`].
#[derive(Debug, Default)]
pub struct Details {
    pub game_id: Option<String>,
    pub launch_option: Option<u32>,
    pub exit_code: Option<i32>,
    pub signal: Option<String>,
    pub duration_secs: Option<u64>,
    pub output: Vec<String>,
    pub source: Option<String>,
}

impl Incidents {
    pub fn new(
        outbox: Arc<Outbox>,
        revision: Option<String>,
        notify: Box<dyn Fn() + Send + Sync>,
    ) -> Self {
        Self {
            outbox,
            revision: Mutex::new(revision),
            limiter: Mutex::new(Limiter::default()),
            notify,
        }
    }

    /// The deployment revision the station now runs.
    pub fn set_revision(&self, revision: Option<String>) {
        *lock_or_recover(&self.revision) = revision;
    }

    pub fn report(&self, kind: IncidentKind, message: &str, details: Details) {
        self.report_at(kind, message, details, super::model::now_iso());
    }

    fn report_at(&self, kind: IncidentKind, message: &str, details: Details, at: String) {
        if self.outbox.len() >= MAX_QUEUED {
            return;
        }
        let record = IncidentRecord {
            id: uuid::Uuid::new_v4().to_string(),
            kind,
            at,
            game_id: details.game_id,
            launch_option: details.launch_option,
            revision: lock_or_recover(&self.revision).clone(),
            message: truncate_chars(message, MAX_MESSAGE_CHARS),
            exit_code: details.exit_code,
            signal: details.signal,
            duration_secs: details.duration_secs,
            output: details
                .output
                .iter()
                .take(MAX_OUTPUT_LINES)
                .map(|l| truncate_chars(l, MAX_LINE_CHARS))
                .collect(),
            source: details.source.map(|s| truncate_chars(&s, MAX_SOURCE_CHARS)),
            launcher_version: env!("CARGO_PKG_VERSION").to_string(),
        };
        // Not `log::error!`: that would come straight back here.
        match self.outbox.append(&record) {
            Ok(()) => (self.notify)(),
            Err(e) => log::warn!("remote: cannot record an incident: {e}"),
        }
    }

    fn launcher_error(&self, error: LauncherError) {
        if !lock_or_recover(&self.limiter).allow(&error.message, Instant::now()) {
            return;
        }
        self.report_at(
            IncidentKind::LauncherError,
            &error.message,
            Details {
                source: Some(error.source),
                ..error.details
            },
            error.at,
        );
    }
}

struct LauncherError {
    message: String,
    source: String,
    at: String,
    details: Details,
}

enum LogSink {
    /// Remote management hasn't started (yet): keep the first few.
    Early(Vec<LauncherError>),
    Active(Arc<Incidents>),
}

static LOG_SINK: Mutex<LogSink> = Mutex::new(LogSink::Early(Vec::new()));

/// Sends launcher errors to `incidents` from now on, starting with the ones
/// logged during boot.
pub fn install(incidents: &Arc<Incidents>) {
    let early = match std::mem::replace(
        &mut *lock_or_recover(&LOG_SINK),
        LogSink::Active(Arc::clone(incidents)),
    ) {
        LogSink::Early(errors) => errors,
        LogSink::Active(_) => Vec::new(),
    };
    for error in early {
        incidents.launcher_error(error);
    }

    let for_panics = Arc::clone(incidents);
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        for_panics.report(
            IncidentKind::LauncherPanic,
            &info.to_string(),
            Details {
                source: Some(format!("thread {}", thread.name().unwrap_or("unnamed"))),
                ..Details::default()
            },
        );
        previous(info);
    }));
}

/// The message of a record the logger already formatted
/// (`<time> [<level>] <target>: <message>`, see `logging::build_plugin`).
fn unformatted(formatted: &str, record: &log::Record) -> String {
    let prefix = format!("[{}] {}: ", record.level(), record.target());
    match formatted.split_once(&prefix) {
        Some((_, message)) => message.to_string(),
        None => formatted.to_string(),
    }
}

thread_local! {
    /// This thread is logging an error it submits itself ([`log_error`]).
    static SUBMITTED_SEPARATELY: Cell<bool> = const { Cell::new(false) };
}

/// Logs an error whose incident carries `details` next to the message. The
/// details' output follows the message in the log file.
pub fn log_error(source: &str, message: &str, details: Details) {
    let mut text = message.to_string();
    for line in &details.output {
        text.push_str("\n    ");
        text.push_str(line);
    }
    // The logger calls `capture` on this thread, before `log!` returns.
    SUBMITTED_SEPARATELY.with(|s| s.set(true));
    log::error!(target: source, "{text}");
    SUBMITTED_SEPARATELY.with(|s| s.set(false));
    submit(LauncherError {
        message: message.to_string(),
        source: source.to_string(),
        at: super::model::now_iso(),
        details,
    });
}

fn capture(record: &log::Record) {
    if record.level() != log::Level::Error || SUBMITTED_SEPARATELY.with(Cell::get) {
        return;
    }
    submit(LauncherError {
        message: unformatted(&record.args().to_string(), record),
        source: record.target().to_string(),
        at: super::model::now_iso(),
        details: Details::default(),
    });
}

fn submit(error: LauncherError) {
    // Cloned out so the queue's disk write happens without the sink locked.
    let incidents = match &mut *lock_or_recover(&LOG_SINK) {
        LogSink::Early(errors) => {
            if errors.len() < MAX_EARLY_ERRORS {
                errors.push(error);
            }
            return;
        }
        LogSink::Active(incidents) => Arc::clone(incidents),
    };
    incidents.launcher_error(error);
}

/// A logger target that hands every error record to the incident queue. With
/// remote management off the records only ever fill the small boot buffer.
pub fn log_target() -> fern::Dispatch {
    fern::Dispatch::new()
        .level(log::LevelFilter::Error)
        .chain(fern::Output::call(capture))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn queue(dir: &tempfile::TempDir) -> (Arc<Incidents>, Arc<Outbox>, Arc<AtomicUsize>) {
        let outbox = Arc::new(Outbox::new(dir.path().join("remote/incidents.jsonl")));
        let woken = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&woken);
        let incidents = Arc::new(Incidents::new(
            Arc::clone(&outbox),
            Some("rev".into()),
            Box::new(move || {
                counter.fetch_add(1, Ordering::SeqCst);
            }),
        ));
        (incidents, outbox, woken)
    }

    #[test]
    fn a_stopped_or_normal_exit_is_not_an_incident() {
        let normal = GameExit {
            exit_code: Some(0),
            duration_secs: 600,
            ..GameExit::default()
        };
        assert_eq!(classify_exit(&normal), None);
        // No exit status at all (Steam, emulators) after a real session.
        assert_eq!(
            classify_exit(&GameExit {
                duration_secs: EARLY_EXIT_SECS,
                ..GameExit::default()
            }),
            None
        );
        // The launcher's own SIGKILL, whatever the status says.
        assert_eq!(
            classify_exit(&GameExit {
                signal: Some(libc::SIGKILL),
                exit_code: None,
                stop_requested: true,
                duration_secs: 2,
            }),
            None
        );
    }

    #[test]
    fn crashes_error_codes_and_early_exits_are_told_apart() {
        let (kind, message) = classify_exit(&GameExit {
            signal: Some(libc::SIGSEGV),
            duration_secs: 900,
            ..GameExit::default()
        })
        .unwrap();
        assert_eq!(kind, IncidentKind::GameCrashed);
        assert!(message.contains("SIGSEGV"), "{message}");

        let (kind, message) = classify_exit(&GameExit {
            exit_code: Some(3),
            duration_secs: 900,
            ..GameExit::default()
        })
        .unwrap();
        assert_eq!(kind, IncidentKind::GameExitError);
        assert!(message.contains("code 3"), "{message}");

        // A failing exit code wins over "closed early".
        assert_eq!(
            classify_exit(&GameExit {
                exit_code: Some(1),
                duration_secs: 0,
                ..GameExit::default()
            })
            .unwrap()
            .0,
            IncidentKind::GameExitError
        );
        assert_eq!(
            classify_exit(&GameExit {
                duration_secs: 3,
                ..GameExit::default()
            })
            .unwrap()
            .0,
            IncidentKind::GameEarlyExit
        );
    }

    #[test]
    fn exit_status_keeps_the_signal() {
        let mut child = std::process::Command::new("sh")
            .args(["-c", "kill -SEGV $$"])
            .spawn()
            .unwrap();
        let exit = GameExit::of(child.wait().ok(), false);
        assert_eq!(exit.signal, Some(libc::SIGSEGV));
        assert_eq!(exit.exit_code, None);
        assert_eq!(
            GameExit::of(None, true),
            GameExit {
                stop_requested: true,
                ..GameExit::default()
            }
        );
    }

    #[test]
    fn the_output_tail_is_bounded() {
        let tail = OutputTail::default();
        tail.push("   ");
        for i in 0..(MAX_OUTPUT_LINES + 5) {
            tail.push(&format!("line {i}"));
        }
        tail.push(&"x".repeat(MAX_LINE_CHARS * 2));
        let lines = tail.lines();
        assert_eq!(lines.len(), MAX_OUTPUT_LINES);
        assert_eq!(lines[0], "line 6");
        assert_eq!(lines.last().unwrap().chars().count(), MAX_LINE_CHARS);
    }

    #[test]
    fn an_incident_is_queued_with_the_protocol_field_names() {
        let dir = tempfile::TempDir::new().unwrap();
        let (incidents, outbox, woken) = queue(&dir);
        incidents.report(
            IncidentKind::GameCrashed,
            &"m".repeat(MAX_MESSAGE_CHARS + 10),
            Details {
                game_id: Some("celeste".into()),
                launch_option: Some(2),
                signal: Some("SIGSEGV".into()),
                duration_secs: Some(42),
                output: vec!["boom".into()],
                ..Details::default()
            },
        );
        assert_eq!(woken.load(Ordering::SeqCst), 1);
        let pending = outbox.pending(10).unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].message.chars().count(), MAX_MESSAGE_CHARS);
        assert_eq!(pending[0].revision.as_deref(), Some("rev"));
        let v = serde_json::to_value(&pending[0]).unwrap();
        assert_eq!(v["kind"], "game_crashed");
        for key in [
            "id",
            "at",
            "gameId",
            "launchOption",
            "revision",
            "message",
            "exitCode",
            "signal",
            "durationSecs",
            "output",
            "source",
            "launcherVersion",
        ] {
            assert!(v.get(key).is_some(), "missing {key}");
        }
    }

    #[test]
    fn repeated_launcher_errors_are_reported_once_and_capped() {
        let mut limiter = Limiter::default();
        let start = Instant::now();
        assert!(limiter.allow("disk full", start));
        assert!(!limiter.allow("disk full", start + Duration::from_secs(60)));
        assert!(limiter.allow("disk full", start + SAME_ERROR_EVERY));

        let mut limiter = Limiter::default();
        for i in 0..MAX_ERRORS_PER_HOUR {
            assert!(limiter.allow(&format!("error {i}"), start));
        }
        assert!(!limiter.allow("one too many", start));
        assert!(limiter.allow("an hour later", start + Duration::from_secs(3600)));
    }

    #[test]
    fn a_full_queue_drops_new_incidents() {
        let dir = tempfile::TempDir::new().unwrap();
        let (incidents, outbox, _) = queue(&dir);
        for _ in 0..MAX_QUEUED {
            outbox
                .append(&IncidentRecord {
                    id: uuid::Uuid::new_v4().to_string(),
                    kind: IncidentKind::LauncherError,
                    at: String::new(),
                    game_id: None,
                    launch_option: None,
                    revision: None,
                    message: String::new(),
                    exit_code: None,
                    signal: None,
                    duration_secs: None,
                    output: vec![],
                    source: None,
                    launcher_version: String::new(),
                })
                .unwrap();
        }
        incidents.report(IncidentKind::LaunchFailed, "nope", Details::default());
        assert_eq!(outbox.len(), MAX_QUEUED);
    }

    #[test]
    fn details_of_a_launcher_error_are_kept_within_the_protocol_bounds() {
        let dir = tempfile::TempDir::new().unwrap();
        let (incidents, outbox, _) = queue(&dir);
        incidents.launcher_error(LauncherError {
            message: "webview: it crashed".into(),
            source: "webview_watchdog".into(),
            at: String::new(),
            details: Details {
                signal: Some("SIGSEGV".into()),
                duration_secs: Some(1500),
                output: vec!["y".repeat(MAX_LINE_CHARS + 1); MAX_OUTPUT_LINES + 1],
                ..Details::default()
            },
        });
        let record = outbox.pending(1).unwrap().remove(0);
        assert_eq!(record.kind, IncidentKind::LauncherError);
        assert_eq!(record.source.as_deref(), Some("webview_watchdog"));
        assert_eq!(record.signal.as_deref(), Some("SIGSEGV"));
        assert_eq!(record.duration_secs, Some(1500));
        assert_eq!(record.output.len(), MAX_OUTPUT_LINES);
        assert_eq!(record.output[0].chars().count(), MAX_LINE_CHARS);
    }

    #[test]
    fn the_logger_prefix_is_stripped_from_a_captured_error() {
        let record = log::Record::builder()
            .level(log::Level::Error)
            .target("sidequest_launcher::remote")
            .build();
        assert_eq!(
            unformatted(
                "2026-12-09 10:00:00.000 [ERROR] sidequest_launcher::remote: cannot read: it broke",
                &record
            ),
            "cannot read: it broke"
        );
        assert_eq!(unformatted("plain", &record), "plain");
    }
}
