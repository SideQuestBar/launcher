// SPDX-License-Identifier: GPL-3.0-or-later
//! What is known about a crash of the page's web process, for the error the
//! watchdog logs (`webview_watchdog.rs`) and the incident made of it.
//!
//! Two parts, because the most telling one comes late:
//!
//! - **The state it crashed in** ([`Recorder`]), reported right away: how the
//!   process's memory, open files, memory maps, threads and CPU use developed
//!   since it started, the graphics memory, what was on screen and the last
//!   lines of the launcher's log. A leak that ends at a limit shows here.
//! - **The crash itself** ([`follow_up`]), reported by the next launcher:
//!   `systemd-coredump` takes up to a minute to write the signal and the
//!   stack trace to the journal, and the cabinet shouldn't show a dead page
//!   for that long. What to look for waits in `<appdata>/webview-crash.json`.
//!
//! The journal's record of a crash also holds the environment of the process
//! (`COREDUMP_ENVIRON`), which is never read: it can contain secrets.
//!
//! Cost: a few `/proc` reads every [`SAMPLE_EVERY`] on the watchdog's thread,
//! and with an NVIDIA GPU one `nvidia-smi` every [`GPU_EVERY`] while no game
//! runs (its driver has no other interface for the memory in use).

use crate::remote::incidents::{self, Details};
use crate::remote::metrics;
use crate::util::{raise_open_files_limit, run_with_timeout, sanitize_child_env};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const SAMPLE_EVERY: Duration = Duration::from_secs(15);
const GPU_EVERY: Duration = Duration::from_secs(5 * 60);
/// Samples kept for the trend: one a minute, for the last two hours.
const HISTORY_EVERY: Duration = Duration::from_secs(60);
const HISTORY_LEN: usize = 120;
/// Lines of a report (at most `incidents::MAX_OUTPUT_LINES` in total).
const TREND_LINES: usize = 10;
const ACTIVITY_LINES: usize = 10;
const LOG_LINES: usize = 8;
const FRAME_LINES: usize = 18;
const MAIN_THREAD_LINES: usize = 6;
const JOURNAL_LINES: usize = 10;
const LOG_TAIL_BYTES: u64 = 256 * 1024;

/// How many files the web process may have open. NVIDIA's 580 driver leaves
/// one open for many of the frames WebKitGTK draws before 2.54.4
/// (<https://bugs.webkit.org/show_bug.cgi?id=332147>), and at the usual 1024
/// the page freezes after some 15 minutes of use. This is the highest limit
/// systemd gives a session's programs.
const WEB_OPEN_FILES: u64 = 524_288;

const CRASH_FILE: &str = "webview-crash.json";
/// How long the crash record may take to appear in the journal.
const COREDUMP_WAIT: Duration = Duration::from_secs(5 * 60);
const COREDUMP_POLL: Duration = Duration::from_secs(10);
const JOURNAL_TIMEOUT: Duration = Duration::from_secs(20);
/// The journal's record holds the process's whole memory map: some 200 KiB.
const JOURNAL_MAX_BYTES: u64 = 8 * 1024 * 1024;
/// `systemd-coredump`'s message id (`SD_MESSAGE_COREDUMP`).
const COREDUMP_MESSAGE_ID: &str = "fc2e22bc6ee647b6b90729ab34a250b1";
const SOURCE: &str = "sidequest_launcher_lib::webview_watchdog";

// ── processes ───────────────────────────────────────────────────────────────

/// A WebKit process started by this launcher.
#[derive(Debug, PartialEq)]
pub struct WebkitChild {
    /// The page's own process, as opposed to WebKit's network process.
    pub web: bool,
    pub rss_kb: u64,
}

fn status_field<'a>(status: &'a str, key: &str) -> Option<&'a str> {
    status
        .lines()
        .find_map(|l| l.strip_prefix(key)?.strip_prefix(':'))
        .map(str::trim)
}

/// The leading number of a `/proc/<pid>/status` field (`421000 kB`), or 0.
fn status_number(status: &str, key: &str) -> u64 {
    status_field(status, key)
        .and_then(|v| v.split_whitespace().next()?.parse().ok())
        .unwrap_or(0)
}

/// Reads a `/proc/<pid>/status`; `None` unless it is a WebKit process of
/// `parent`.
fn webkit_child(status: &str, parent: u32) -> Option<WebkitChild> {
    // The kernel cuts `comm` at 15 characters: "WebKitWebProces",
    // "WebKitNetworkPr".
    let name = status_field(status, "Name")?;
    if !name.starts_with("WebKit") || status_field(status, "PPid")?.parse::<u32>().ok()? != parent {
        return None;
    }
    Some(WebkitChild {
        web: name.starts_with("WebKitWebProc"),
        rss_kb: status_number(status, "VmRSS"),
    })
}

/// The WebKit processes started by `parent`, by pid.
pub fn webkit_children(parent: u32) -> Vec<(u32, WebkitChild)> {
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

/// Open files of a process, by what they are.
#[derive(Debug, Clone, Default, PartialEq)]
struct OpenFiles {
    total: u32,
    kinds: BTreeMap<String, u32>,
    /// Size of the graphics buffers among them.
    dmabuf_bytes: u64,
}

/// What an entry of `/proc/<pid>/fd` points to, without what makes each one
/// different (inode numbers, file names).
fn kind_of_file(link: &str) -> String {
    if let Some(anon) = link.strip_prefix("anon_inode:") {
        return anon.trim_matches(|c| c == '[' || c == ']').to_string();
    }
    for (prefix, kind) in [
        ("/dmabuf", "dmabuf"),
        ("/memfd:", "memfd"),
        ("/dev/shm/", "shm"),
        ("socket:", "socket"),
        ("pipe:", "pipe"),
    ] {
        if link.starts_with(prefix) {
            return kind.to_string();
        }
    }
    if link.starts_with("/dev/") {
        return link.to_string();
    }
    "file".to_string()
}

impl OpenFiles {
    fn add(&mut self, link: &str) {
        self.total += 1;
        *self.kinds.entry(kind_of_file(link)).or_default() += 1;
    }

    fn of(pid: u32) -> Self {
        let mut files = Self::default();
        let Ok(entries) = std::fs::read_dir(format!("/proc/{pid}/fd")) else {
            return files;
        };
        for entry in entries.flatten() {
            let Ok(link) = std::fs::read_link(entry.path()) else {
                continue;
            };
            let link = link.to_string_lossy();
            files.add(&link);
            if link.starts_with("/dmabuf") {
                let fd = entry.file_name();
                let info = format!("/proc/{pid}/fdinfo/{}", fd.to_string_lossy());
                files.dmabuf_bytes += std::fs::read_to_string(info)
                    .map(|text| status_number(&text, "size"))
                    .unwrap_or(0);
            }
        }
        files
    }

    /// Reads the journal's `COREDUMP_OPEN_FDS`: a line `<fd>:<link>` per open
    /// file, each followed by its `fdinfo`.
    fn from_coredump(text: &str) -> Self {
        let mut files = Self::default();
        let mut dmabuf = false;
        for line in text.lines() {
            let Some((key, value)) = line.split_once(':') else {
                continue;
            };
            if !key.is_empty() && key.bytes().all(|b| b.is_ascii_digit()) {
                files.add(value);
                dmabuf = value.starts_with("/dmabuf");
            } else if dmabuf && key == "size" {
                files.dmabuf_bytes += value.trim().parse::<u64>().unwrap_or(0);
            }
        }
        files
    }

    /// `950 (dmabuf 700 = 1200 MiB, eventfd 100, socket 12)`
    fn describe(&self, max_kinds: usize) -> String {
        let mut kinds: Vec<_> = self.kinds.iter().collect();
        kinds.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        let list: Vec<String> = kinds
            .iter()
            .take(max_kinds)
            .map(|(kind, n)| match (kind.as_str(), self.dmabuf_bytes) {
                ("dmabuf", bytes) if bytes > 0 => format!("dmabuf {n} = {} MiB", bytes >> 20),
                _ => format!("{kind} {n}"),
            })
            .collect();
        if list.is_empty() {
            self.total.to_string()
        } else {
            format!("{} ({})", self.total, list.join(", "))
        }
    }
}

/// A process at one moment.
#[derive(Debug, Clone, Default, PartialEq)]
struct ProcessState {
    rss_mb: u64,
    anon_mb: u64,
    shmem_mb: u64,
    swap_mb: u64,
    threads: u64,
    maps: usize,
    files: OpenFiles,
}

impl ProcessState {
    fn new(status: &str, maps: usize, files: OpenFiles) -> Self {
        let mb = |key| status_number(status, key) / 1024;
        Self {
            rss_mb: mb("VmRSS"),
            anon_mb: mb("RssAnon"),
            shmem_mb: mb("RssShmem"),
            swap_mb: mb("VmSwap"),
            threads: status_number(status, "Threads"),
            maps,
            files,
        }
    }

    fn of(pid: u32) -> Option<Self> {
        let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
        let maps = std::fs::read(format!("/proc/{pid}/maps"))
            .map(|text| text.iter().filter(|b| **b == b'\n').count())
            .unwrap_or(0);
        Some(Self::new(&status, maps, OpenFiles::of(pid)))
    }

    fn memory(&self) -> String {
        format!(
            "{} MiB (anonymous {}, shared {}, swapped {})",
            self.rss_mb, self.anon_mb, self.shmem_mb, self.swap_mb
        )
    }
}

/// CPU time used (clock ticks) and start time (clock ticks since boot), from
/// `/proc/<pid>/stat`.
fn parse_stat(stat: &str) -> Option<(u64, u64)> {
    // The second field is the name, which can contain anything.
    let fields: Vec<&str> = stat.rsplit_once(')')?.1.split_whitespace().collect();
    let number = |i: usize| fields.get(i)?.parse::<u64>().ok();
    Some((number(11)? + number(12)?, number(19)?))
}

fn ticks_per_second() -> f64 {
    // SAFETY: sysconf has no preconditions.
    let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    if ticks > 0 {
        ticks as f64
    } else {
        100.0
    }
}

/// The soft limit on open files, from `/proc/<pid>/limits`.
fn open_files_limit(limits: &str) -> Option<String> {
    let line = limits.lines().find(|l| l.starts_with("Max open files"))?;
    line.split_whitespace().nth(3).map(str::to_string)
}

// ── the state it crashed in ─────────────────────────────────────────────────

#[derive(Debug, Clone)]
struct Sample {
    at: Instant,
    web: ProcessState,
    /// Since the previous sample.
    cpu_percent: Option<f64>,
    cpu_ticks: u64,
    age: Duration,
    /// Of all processes together.
    gpu_mb: Option<u64>,
}

/// Follows the page's web process, so that its last minutes are known once it
/// is gone.
pub struct Recorder {
    parent: u32,
    pid: Option<u32>,
    files_limit: Option<String>,
    first: Option<Sample>,
    history: VecDeque<Sample>,
    latest: Option<Sample>,
    last_try: Option<Instant>,
    gpu: Option<(Instant, u64)>,
}

impl Recorder {
    pub fn new() -> Self {
        Self {
            parent: std::process::id(),
            pid: None,
            files_limit: None,
            first: None,
            history: VecDeque::new(),
            latest: None,
            last_try: None,
            gpu: None,
        }
    }

    /// The web process followed last, dead or alive.
    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    /// How long the web process had been running at `at`.
    pub fn age_at(&self, at: Instant) -> Option<Duration> {
        let last = self.latest.as_ref()?;
        Some(last.age + at.saturating_duration_since(last.at))
    }

    /// Takes a sample when one is due. `quiet`: a game runs, so nothing but
    /// `/proc` is touched.
    pub fn tick(&mut self, now: Instant, quiet: bool) {
        if self
            .last_try
            .is_some_and(|at| now.duration_since(at) < SAMPLE_EVERY)
        {
            return;
        }
        self.last_try = Some(now);
        let Some(pid) = self.find_web_process() else {
            return;
        };
        if self.pid != Some(pid) {
            self.pid = Some(pid);
            self.first = None;
            self.latest = None;
            self.history.clear();
            if let Err(e) = raise_open_files_limit(pid, WEB_OPEN_FILES) {
                log::warn!("webview: cannot raise the web process's open files limit: {e}");
            }
            self.files_limit = std::fs::read_to_string(format!("/proc/{pid}/limits"))
                .ok()
                .and_then(|text| open_files_limit(&text));
        }
        let (Some(web), Some((cpu_ticks, started))) = (
            ProcessState::of(pid),
            std::fs::read_to_string(format!("/proc/{pid}/stat"))
                .ok()
                .and_then(|text| parse_stat(&text)),
        ) else {
            return;
        };
        if !quiet
            && self
                .gpu
                .is_none_or(|(at, _)| now.duration_since(at) >= GPU_EVERY)
        {
            self.gpu = gpu_memory_mb().map(|mb| (now, mb));
        }
        let cpu_percent = self.latest.as_ref().map(|last| {
            let secs = now.duration_since(last.at).as_secs_f64().max(1.0);
            cpu_ticks.saturating_sub(last.cpu_ticks) as f64 / ticks_per_second() / secs * 100.0
        });
        self.record(Sample {
            at: now,
            web,
            cpu_percent,
            cpu_ticks,
            age: process_age(started),
            gpu_mb: self
                .gpu
                .filter(|(at, _)| now.duration_since(*at) < GPU_EVERY)
                .map(|(_, mb)| mb),
        });
    }

    fn find_web_process(&self) -> Option<u32> {
        let is_web = |pid: u32| {
            std::fs::read_to_string(format!("/proc/{pid}/status"))
                .ok()
                .and_then(|status| webkit_child(&status, self.parent))
                .is_some_and(|child| child.web)
        };
        if let Some(pid) = self.pid.filter(|pid| is_web(*pid)) {
            return Some(pid);
        }
        webkit_children(self.parent)
            .into_iter()
            .find(|(_, child)| child.web)
            .map(|(pid, _)| pid)
    }

    fn record(&mut self, sample: Sample) {
        if self.first.is_none() {
            self.first = Some(sample.clone());
        }
        if self
            .history
            .back()
            .is_none_or(|last| sample.at.duration_since(last.at) >= HISTORY_EVERY)
        {
            if self.history.len() == HISTORY_LEN {
                self.history.pop_front();
            }
            self.history.push_back(sample.clone());
        }
        self.latest = Some(sample);
    }

    /// The first sample, the last one, and evenly spaced ones in between.
    fn trend(&self) -> Vec<&Sample> {
        let mut all: Vec<&Sample> = self.first.iter().collect();
        all.extend(&self.history);
        all.extend(&self.latest);
        all.dedup_by_key(|s| s.at);
        spread(all, TREND_LINES)
    }

    /// The lines of a report. `at`: when the process ended (or now, for one
    /// that hangs).
    pub fn describe(&self, at: Instant, activity: &[(Instant, String)]) -> Vec<String> {
        let mut out = Vec::new();
        match (&self.latest, self.pid) {
            (Some(last), Some(pid)) => {
                out.push(format!(
                    "Web process {pid}: ran for {}, last measured {} before the end",
                    duration(self.age_at(at).unwrap_or(last.age)),
                    duration(at.saturating_duration_since(last.at)),
                ));
                out.push(format!("Memory: {}", last.web.memory()));
                out.push(format!(
                    "Open files: {}, limit {}",
                    last.web.files.describe(8),
                    self.files_limit.as_deref().unwrap_or("unknown"),
                ));
                out.push(format!(
                    "Memory maps: {}, limit {}; threads: {}",
                    last.web.maps,
                    read_trimmed("/proc/sys/vm/max_map_count").unwrap_or_else(|| "unknown".into()),
                    last.web.threads,
                ));
            }
            _ => out.push("Web process: it ended before it was measured once".into()),
        }
        if let Some(own) = ProcessState::of(self.parent) {
            out.push(format!(
                "Launcher process: memory {}, open files {}",
                own.memory(),
                own.files.describe(4)
            ));
        }
        out.push(machine());
        out.push(versions());

        let trend = self.trend();
        if !trend.is_empty() {
            out.push("How the web process developed:".into());
            out.extend(trend.into_iter().map(|s| trend_line(s, at)));
        }
        if !activity.is_empty() {
            out.push("On screen:".into());
            let skip = activity.len().saturating_sub(ACTIVITY_LINES);
            out.extend(
                activity[skip..]
                    .iter()
                    .map(|(since, what)| format!("  {} {what}", before(*since, at))),
            );
        }
        // Whatever room is left goes to the log.
        let room = incidents::MAX_OUTPUT_LINES.saturating_sub(out.len() + 1);
        let log = log_tail(room.min(LOG_LINES));
        if !log.is_empty() {
            out.push("Launcher log:".into());
            out.extend(log.into_iter().map(|l| format!("  {l}")));
        }
        out
    }

    /// How many files the web process had open when last measured.
    pub fn open_files(&self) -> Option<u32> {
        self.latest.as_ref().map(|s| s.web.files.total)
    }

    pub fn memory_mb(&self) -> Option<u64> {
        self.latest.as_ref().map(|s| s.web.rss_mb)
    }
}

/// `max` of `items`, evenly spaced, always with the first and the last.
fn spread<T>(items: Vec<T>, max: usize) -> Vec<T> {
    let len = items.len();
    if len <= max || max < 2 {
        return items;
    }
    let wanted: Vec<usize> = (0..max).map(|i| i * (len - 1) / (max - 1)).collect();
    items
        .into_iter()
        .enumerate()
        .filter(|(i, _)| wanted.contains(i))
        .map(|(_, item)| item)
        .collect()
}

fn trend_line(s: &Sample, end: Instant) -> String {
    let mut line = format!(
        "  {} {} MiB (anonymous {}, shared {}), {} files",
        before(s.at, end),
        s.web.rss_mb,
        s.web.anon_mb,
        s.web.shmem_mb,
        s.web.files.total,
    );
    if let Some(n) = s.web.files.kinds.get("dmabuf") {
        line.push_str(&format!(" (dmabuf {n})"));
    }
    line.push_str(&format!(", {} maps, {} threads", s.web.maps, s.web.threads));
    if let Some(cpu) = s.cpu_percent {
        line.push_str(&format!(", CPU {cpu:.0} %"));
    }
    if let Some(gpu) = s.gpu_mb {
        line.push_str(&format!(", GPU memory {gpu} MiB"));
    }
    line
}

/// `42 s`, `25 min 41 s`, `3 h 5 min`.
fn duration(d: Duration) -> String {
    let secs = d.as_secs();
    match secs {
        0..=59 => format!("{secs} s"),
        60..=3599 => format!("{} min {} s", secs / 60, secs % 60),
        _ => format!("{} h {} min", secs / 3600, secs % 3600 / 60),
    }
}

/// When something was, counted back from the end.
fn before(at: Instant, end: Instant) -> String {
    format!("-{}:", duration(end.saturating_duration_since(at)))
}

fn read_trimmed(path: &str) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
}

/// `started`: clock ticks after boot.
fn process_age(started: u64) -> Duration {
    let uptime = read_trimmed("/proc/uptime")
        .and_then(|t| t.split_whitespace().next()?.parse::<f64>().ok())
        .unwrap_or(0.0);
    Duration::from_secs_f64((uptime - started as f64 / ticks_per_second()).max(0.0))
}

/// Graphics memory in use, by all processes together.
fn gpu_memory_mb() -> Option<u64> {
    if let Some(bytes) =
        metrics::gpu(Path::new("/sys/class/drm")).and_then(|gpu| gpu.vram_used_bytes)
    {
        return Some(bytes >> 20);
    }
    if !Path::new("/proc/driver/nvidia/version").exists() {
        return None;
    }
    let mut cmd = Command::new("nvidia-smi");
    cmd.args(["--query-gpu=memory.used", "--format=csv,noheader,nounits"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    sanitize_child_env(&mut cmd);
    let (status, stdout) = run_with_timeout(&mut cmd, Duration::from_secs(3)).ok()?;
    if !status.success() {
        return None;
    }
    stdout.lines().next()?.trim().parse().ok()
}

fn machine() -> String {
    let memory = read_trimmed("/proc/meminfo").and_then(|t| metrics::parse_meminfo(&t));
    let load = read_trimmed("/proc/loadavg").unwrap_or_default();
    let load = load.split_whitespace().next().unwrap_or("unknown");
    match memory {
        Some(m) => format!(
            "Machine: {} of {} MiB memory available, {} of {} MiB swap free, load {load}",
            m.available_bytes >> 20,
            m.total_bytes >> 20,
            m.swap_free_bytes >> 20,
            m.swap_total_bytes >> 20,
        ),
        None => format!("Machine: load {load}"),
    }
}

fn versions() -> String {
    // SAFETY: these return constants of the loaded library.
    let webkit = unsafe {
        use webkit2gtk::ffi;
        format!(
            "{}.{}.{}",
            ffi::webkit_get_major_version(),
            ffi::webkit_get_minor_version(),
            ffi::webkit_get_micro_version()
        )
    };
    let mut parts = vec![format!("Versions: WebKitGTK {webkit}")];
    if let Some(kernel) = read_trimmed("/proc/sys/kernel/osrelease") {
        parts.push(format!("Linux {kernel}"));
    }
    if let Some(nvidia) = read_trimmed("/sys/module/nvidia/version") {
        parts.push(format!("NVIDIA {nvidia}"));
    }
    if let Ok(session) = std::env::var("XDG_SESSION_TYPE") {
        parts.push(format!("{session} session"));
    }
    parts.push(
        if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_some() {
            "software rendering".into()
        } else {
            "GPU rendering".into()
        },
    );
    parts.join(", ")
}

/// The last lines of the launcher's own log that say something: without the
/// debug output, and without the focus loop, which writes several every 5 s.
fn log_tail(max: usize) -> Vec<String> {
    let newest = crate::logging::log_files()
        .into_iter()
        .max_by_key(|p| p.metadata().and_then(|m| m.modified()).ok());
    let Some(mut file) = newest.and_then(|p| std::fs::File::open(p).ok()) else {
        return Vec::new();
    };
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let mut bytes = Vec::new();
    if file
        .seek(SeekFrom::Start(len.saturating_sub(LOG_TAIL_BYTES)))
        .and_then(|_| file.read_to_end(&mut bytes))
        .is_err()
    {
        return Vec::new();
    }
    last_log_lines(&String::from_utf8_lossy(&bytes), max)
}

fn last_log_lines(text: &str, max: usize) -> Vec<String> {
    let mut lines: Vec<String> = text
        .lines()
        .rev()
        .filter(|l| {
            ["[INFO]", "[WARN]", "[ERROR]"]
                .iter()
                .any(|level| l.contains(level))
                && !l.contains("::window_utils:")
        })
        .take(max)
        .map(str::to_string)
        .collect();
    lines.reverse();
    lines
}

// ── the crash itself ────────────────────────────────────────────────────────

/// A crash whose record still has to be read from the journal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CrashNote {
    pid: Option<u32>,
    /// Unix seconds.
    at: u64,
    ran_secs: Option<u64>,
}

/// Leaves a note for [`follow_up`], normally in the next launcher.
pub fn note_crash(app_data: &Path, pid: Option<u32>, at: SystemTime, ran: Option<Duration>) {
    let note = CrashNote {
        pid,
        at: at
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
        ran_secs: ran.map(|d| d.as_secs()),
    };
    let path = app_data.join(CRASH_FILE);
    let written = serde_json::to_vec(&note)
        .map_err(std::io::Error::other)
        .and_then(|json| crate::remote::model::write_atomic(&path, &json));
    if let Err(e) = written {
        log::warn!("webview: cannot write {}: {e}", path.display());
    }
}

/// Reports what the system recorded about the crash noted in `app_data`, if
/// there is one, on a thread of its own.
pub fn follow_up(app_data: &Path, shutdown: std::sync::Arc<AtomicBool>) {
    let path = app_data.join(CRASH_FILE);
    let Ok(json) = std::fs::read(&path) else {
        return;
    };
    let Ok(note) = serde_json::from_slice::<CrashNote>(&json) else {
        let _ = std::fs::remove_file(&path);
        return;
    };
    let spawned = std::thread::Builder::new()
        .name("webview-crash".into())
        .spawn(move || {
            let Some(found) = wait_for_coredump(&note, &shutdown) else {
                return;
            };
            let (message, details) = crash_report(&note, found);
            incidents::log_error(SOURCE, &message, details);
            // Last: a launcher stopped before this looks again next time.
            let _ = std::fs::remove_file(&path);
        });
    if let Err(e) = spawned {
        log::warn!("webview: cannot look up the crash: {e}");
    }
}

enum Lookup {
    Found(Box<Coredump>),
    /// Why there is nothing to show.
    Missing(String),
}

/// `None` when the launcher ends meanwhile.
fn wait_for_coredump(note: &CrashNote, shutdown: &AtomicBool) -> Option<Lookup> {
    let Some(pid) = note.pid else {
        return Some(Lookup::Missing(
            "The process was too short-lived to look its crash up.".into(),
        ));
    };
    let pattern = read_trimmed("/proc/sys/kernel/core_pattern").unwrap_or_default();
    if !pattern.contains("systemd-coredump") {
        return Some(Lookup::Missing(format!(
            "systemd-coredump doesn't record crashes on this machine (kernel.core_pattern: {pattern})."
        )));
    }
    let deadline = Instant::now() + COREDUMP_WAIT;
    loop {
        if let Some(dump) = read_coredump(pid, note.at) {
            return Some(Lookup::Found(Box::new(dump)));
        }
        if !journal_readable() {
            return Some(Lookup::Missing(
                "This user may not read the system journal, where the signal and the stack trace \
                 are: run `sudo usermod -aG systemd-journal <user>` once and reboot."
                    .into(),
            ));
        }
        if Instant::now() >= deadline {
            return Some(Lookup::Missing(
                "No core dump was recorded: the process was killed from outside (SIGKILL, e.g. \
                 out of memory) or exited by itself."
                    .into(),
            ));
        }
        std::thread::sleep(COREDUMP_POLL);
        if shutdown.load(Ordering::Relaxed) {
            return None;
        }
    }
}

/// Runs `journalctl`; `None` when it fails or prints nothing.
fn journalctl(args: &[String]) -> Option<String> {
    let mut cmd = Command::new("journalctl");
    cmd.args(["--quiet", "--no-pager"])
        .args(args)
        .env("LC_ALL", "C.UTF-8")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    sanitize_child_env(&mut cmd);
    let mut child = cmd.spawn().ok()?;
    let stdout = child.stdout.take()?;
    // Read while it runs: the output is larger than a pipe holds.
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stdout.take(JOURNAL_MAX_BYTES).read_to_end(&mut bytes);
        bytes
    });
    let deadline = Instant::now() + JOURNAL_TIMEOUT;
    while !reader.is_finished() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    // Ends the reader too if it was still waiting.
    let _ = child.kill();
    let _ = child.wait();
    let text = String::from_utf8_lossy(&reader.join().ok()?).into_owned();
    (!text.trim().is_empty()).then_some(text)
}

/// Whether the journal's system part (kernel, crashes) is open to this user.
fn journal_readable() -> bool {
    journalctl(&["-k".into(), "-n1".into(), "-ocat".into()]).is_some()
}

/// What `systemd-coredump` recorded about a crash.
#[derive(Debug, Default, PartialEq)]
struct Coredump {
    /// Unix seconds. WebKit only tells once the dump is written, which takes
    /// a while for a large process.
    at: Option<u64>,
    signal: String,
    thread: String,
    state: Option<ProcessState>,
    /// The thread that crashed.
    frames: Vec<String>,
    /// The page's main thread, when another one crashed.
    main_frames: Vec<String>,
}

fn read_coredump(pid: u32, crashed_at: u64) -> Option<Coredump> {
    let json = journalctl(&[
        "--all".into(),
        "-ojson".into(),
        "-n1".into(),
        // The pid may have been another process's before.
        format!("--since=@{}", crashed_at.saturating_sub(120)),
        "--output-fields=MESSAGE,COREDUMP_TIMESTAMP,COREDUMP_SIGNAL_NAME,COREDUMP_TID,\
         COREDUMP_THREAD_NAME,COREDUMP_OPEN_FDS,COREDUMP_PROC_MAPS,COREDUMP_PROC_STATUS"
            .into(),
        format!("MESSAGE_ID={COREDUMP_MESSAGE_ID}"),
        format!("COREDUMP_PID={pid}"),
    ])?;
    parse_coredump(json.lines().next()?, pid)
}

fn parse_coredump(json: &str, pid: u32) -> Option<Coredump> {
    let entry: serde_json::Value = serde_json::from_str(json).ok()?;
    // A field that isn't printable text comes as an array of its bytes.
    let field = |key: &str| -> Option<String> {
        match entry.get(key)? {
            serde_json::Value::String(s) => Some(s.clone()),
            serde_json::Value::Array(bytes) => {
                let bytes: Vec<u8> = bytes
                    .iter()
                    .filter_map(|b| b.as_u64().map(|b| b as u8))
                    .collect();
                Some(String::from_utf8_lossy(&bytes).into_owned())
            }
            _ => None,
        }
    };
    let message = field("MESSAGE").unwrap_or_default();
    let tid = field("COREDUMP_TID").unwrap_or_else(|| pid.to_string());
    let main = pid.to_string();
    let state = field("COREDUMP_PROC_STATUS").map(|status| {
        ProcessState::new(
            &status,
            field("COREDUMP_PROC_MAPS").map_or(0, |maps| maps.lines().count()),
            OpenFiles::from_coredump(&field("COREDUMP_OPEN_FDS").unwrap_or_default()),
        )
    });
    Some(Coredump {
        // In microseconds.
        at: field("COREDUMP_TIMESTAMP")
            .and_then(|t| t.parse::<u64>().ok())
            .map(|t| t / 1_000_000),
        signal: field("COREDUMP_SIGNAL_NAME").unwrap_or_else(|| "an unknown signal".into()),
        thread: field("COREDUMP_THREAD_NAME").unwrap_or_else(|| tid.clone()),
        state,
        frames: stack_of(&message, &tid),
        main_frames: if tid == main {
            Vec::new()
        } else {
            stack_of(&message, &main)
        },
    })
}

/// A thread's stack from the text of a crash record, without the absolute
/// addresses: they differ every time, the offsets in the libraries don't.
fn stack_of(message: &str, tid: &str) -> Vec<String> {
    let header = format!("Stack trace of thread {tid}:");
    message
        .lines()
        .skip_while(|l| l.trim() != header)
        .skip(1)
        .map(str::trim)
        .take_while(|l| l.starts_with('#'))
        .map(|l| {
            let mut parts = l.split_whitespace();
            let number = parts.next().unwrap_or_default();
            let rest: Vec<&str> = parts.skip(1).collect();
            format!("{number} {}", rest.join(" "))
        })
        .collect()
}

fn crash_report(note: &CrashNote, lookup: Lookup) -> (String, Details) {
    let at = match &lookup {
        Lookup::Found(dump) => dump.at.unwrap_or(note.at),
        Lookup::Missing(_) => note.at,
    };
    let mut out = vec![format!(
        "Web process {}, ended at {}",
        note.pid.map_or("unknown".into(), |p| p.to_string()),
        chrono::DateTime::from_timestamp(at as i64, 0)
            .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
            .unwrap_or_default(),
    )];
    let mut details = Details {
        duration_secs: note.ran_secs,
        ..Details::default()
    };
    let message = match lookup {
        Lookup::Found(dump) => {
            if let Some(state) = &dump.state {
                out.push(format!("Memory: {}", state.memory()));
                out.push(format!(
                    "Open files: {}; memory maps: {}; threads: {}",
                    state.files.describe(6),
                    state.maps,
                    state.threads
                ));
            }
            out.push(format!(
                "Stack of the thread that crashed ({}):",
                dump.thread
            ));
            if dump.frames.is_empty() {
                out.push("  not recorded".into());
            }
            let indented = |l: &String| format!("  {l}");
            out.extend(dump.frames.iter().take(FRAME_LINES).map(indented));
            if !dump.main_frames.is_empty() {
                out.push("Stack of the main thread:".into());
                out.extend(
                    dump.main_frames
                        .iter()
                        .take(MAIN_THREAD_LINES)
                        .map(indented),
                );
            }
            details.signal = Some(dump.signal.clone());
            format!(
                "webview: the web process crashed with {} in thread {}",
                dump.signal, dump.thread
            )
        }
        Lookup::Missing(why) => {
            out.push(why);
            "webview: the web process ended without a crash record".into()
        }
    };
    let room = incidents::MAX_OUTPUT_LINES.saturating_sub(out.len() + 1);
    let journal = journalctl(&[
        "--no-hostname".into(),
        "-oshort-iso".into(),
        "-n5000".into(),
        format!("--since=@{}", at.saturating_sub(90)),
        format!("--until=@{}", note.at.max(at) + 15),
    ])
    .map(|text| journal_lines(&text, room.min(JOURNAL_LINES)))
    .unwrap_or_default();
    if !journal.is_empty() {
        out.push("System journal around the crash:".into());
        out.extend(journal.into_iter().map(|l| format!("  {l}")));
    }
    details.output = out;
    (message, details)
}

/// The journal lines that can have to do with a crash of the page: the GPU
/// driver, the kernel's faults and memory killer, WebKit's own complaints.
fn journal_lines(text: &str, max: usize) -> Vec<String> {
    const TELLING: [&str; 16] = [
        "nvrm",
        "xid",
        "nvidia",
        "amdgpu",
        "i915",
        "[drm",
        "oom",
        "out of memory",
        "memory pressure",
        "segfault",
        "general protection",
        "traps:",
        "webkit",
        "gbm",
        "egl",
        "too many open files",
    ];
    let mut seen = std::collections::HashSet::new();
    let mut lines: Vec<String> = text
        .lines()
        .rev()
        // Continued lines (stack traces) are indented.
        .filter(|l| !l.starts_with(char::is_whitespace))
        .filter(|l| !l.contains("systemd-coredump") && !l.contains("sidequest_launcher_lib"))
        .filter(|l| {
            let lower = l.to_lowercase();
            TELLING.iter().any(|t| lower.contains(t))
        })
        // A driver repeats itself: the last one of each will do.
        .filter(|l| seen.insert(l.split_once(' ').map_or(*l, |(_, text)| text).to_string()))
        .take(max)
        .map(str::to_string)
        .collect();
    lines.reverse();
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    fn sample(at: Instant, rss_mb: u64) -> Sample {
        Sample {
            at,
            web: ProcessState {
                rss_mb,
                threads: 30,
                maps: 1200,
                ..ProcessState::default()
            },
            cpu_percent: Some(3.2),
            cpu_ticks: 0,
            age: secs(0),
            gpu_mb: None,
        }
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
    fn open_files_are_counted_by_kind() {
        let mut files = OpenFiles::default();
        for link in [
            "/dmabuf:",
            "/dmabuf:gem",
            "anon_inode:[eventfd]",
            "anon_inode:sync_file",
            "socket:[123]",
            "socket:[124]",
            "socket:[125]",
            "/memfd:shm (deleted)",
            "/dev/nvidia0",
            "/home/arcade/games/celeste/cover.jpg",
        ] {
            files.add(link);
        }
        files.dmabuf_bytes = 16 << 20;
        assert_eq!(files.total, 10);
        assert_eq!(
            files.describe(3),
            "10 (socket 3, dmabuf 2 = 16 MiB, /dev/nvidia0 1)"
        );
        assert!(!files.describe(20).contains("celeste"));
    }

    #[test]
    fn this_process_can_be_measured() {
        let state = ProcessState::of(std::process::id()).unwrap();
        assert!(state.rss_mb > 0 && state.threads > 0 && state.maps > 0);
        assert!(state.files.total > 0);
        let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
        let (_, started) = parse_stat(&stat).unwrap();
        assert!(process_age(started) < secs(3600));
        let limits = std::fs::read_to_string("/proc/self/limits").unwrap();
        assert!(open_files_limit(&limits).is_some());
    }

    #[test]
    fn stat_is_read_past_a_name_with_spaces_and_parentheses() {
        let stat = "7 (a (b) c) S 1 7 7 0 -1 4194560 1 2 3 4 150 50 0 0 20 0 9 0 98765 1 2 3";
        assert_eq!(parse_stat(stat), Some((200, 98765)));
        assert_eq!(parse_stat("nonsense"), None);
    }

    #[test]
    fn the_trend_covers_the_whole_life_of_the_process() {
        let start = Instant::now();
        let mut recorder = Recorder::new();
        recorder.pid = Some(1234);
        // 25 min, a sample every 15 s, growing by 10 MiB each.
        for i in 0..=100u64 {
            recorder.record(sample(start + SAMPLE_EVERY * i as u32, 300 + i * 10));
        }
        let end = start + secs(1505);
        let trend = recorder.trend();
        assert_eq!(trend.len(), TREND_LINES);
        assert_eq!(trend[0].web.rss_mb, 300);
        assert_eq!(trend[TREND_LINES - 1].web.rss_mb, 1300);

        let activity: Vec<_> = (0..30)
            .map(|i| {
                (
                    end - secs(300 - i * 10),
                    format!("slideshow: game{i} (1.jpg)"),
                )
            })
            .collect();
        let report = recorder.describe(end, &activity);
        assert!(report.len() <= incidents::MAX_OUTPUT_LINES);
        let text = report.join("\n");
        assert!(text.contains("Web process 1234"), "{text}");
        assert!(text.contains("-25 min 5 s: 300 MiB"), "{text}");
        assert!(text.contains("-5 s: 1300 MiB"), "{text}");
        assert!(text.contains("-10 s: slideshow: game29"), "{text}");
        assert!(!text.contains("game19 "), "only the last ones: {text}");
        assert!(text.contains("WebKitGTK 2."), "{text}");
    }

    #[test]
    fn a_process_that_was_never_measured_still_gives_a_report() {
        let report = Recorder::new().describe(Instant::now(), &[]);
        assert!(report[0].contains("before it was measured"), "{report:?}");
    }

    #[test]
    fn the_history_is_bounded_but_keeps_the_first_sample() {
        let start = Instant::now();
        let mut recorder = Recorder::new();
        for i in 0..(HISTORY_LEN as u32 * 2) {
            recorder.record(sample(start + HISTORY_EVERY * i, u64::from(i)));
        }
        assert_eq!(recorder.history.len(), HISTORY_LEN);
        assert_eq!(recorder.trend()[0].web.rss_mb, 0);
    }

    #[test]
    fn the_log_tail_leaves_out_debug_output_and_the_focus_loop() {
        let text = "\
2026-12-22 10:00:00.000 [INFO] sidequest_launcher_lib::library: library: reloaded
2026-12-22 10:00:01.000 [DEBUG] gilrs::ff: noise
2026-12-22 10:00:02.000 [INFO] sidequest_launcher_lib::window_utils: kwin start()
2026-12-22 10:00:03.000 [WARN] webview: Media preload timed out
";
        let lines = last_log_lines(text, 8);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("reloaded") && lines[1].contains("preload"));
        assert_eq!(last_log_lines(text, 1).len(), 1);
    }

    fn coredump_json(tid: u32) -> String {
        serde_json::json!({
            "MESSAGE": "Process 100 (WebKitWebProces) of user 1000 dumped core.\n\n\
                Module libLLVM.so without build-id.\n\
                Stack trace of thread 105:\n\
                #0  0x00007fc25c2ad74b pthread_kill (libc.so.6 + 0xad74b)\n\
                #1  0x00007fc25dbadfba n/a (libnvidia-eglcore.so.580 + 0x15adfba)\n\n\
                Stack trace of thread 100:\n\
                #0  0x00007fc25c33c742 __poll (libc.so.6 + 0x13c742)\n\
                ELF object binary architecture: AMD x86-64",
            "COREDUMP_SIGNAL_NAME": "SIGSEGV",
            "COREDUMP_TIMESTAMP": "990000000",
            "COREDUMP_TID": tid.to_string(),
            "COREDUMP_THREAD_NAME": "SkiaGPUWorker",
            // As journalctl writes a field with unprintable bytes.
            "COREDUMP_PROC_STATUS": "VmRSS:\t2048 kB\nThreads:\t36\n".as_bytes(),
            "COREDUMP_PROC_MAPS": "a\nb\nc\n",
            "COREDUMP_OPEN_FDS": "0:/dev/null\npos:\t0\n\n9:/dmabuf:\nsize:\t8388608\n\n\
                12:socket:[1]\npos:\t0\nsize:\t99\n",
        })
        .to_string()
    }

    #[test]
    fn a_crash_record_gives_the_signal_the_stack_and_the_state() {
        let dump = parse_coredump(&coredump_json(105), 100).unwrap();
        assert_eq!(dump.signal, "SIGSEGV");
        assert_eq!(dump.at, Some(990));
        assert_eq!(
            dump.frames,
            [
                "#0 pthread_kill (libc.so.6 + 0xad74b)",
                "#1 n/a (libnvidia-eglcore.so.580 + 0x15adfba)"
            ]
        );
        assert_eq!(dump.main_frames, ["#0 __poll (libc.so.6 + 0x13c742)"]);
        let state = dump.state.as_ref().unwrap();
        assert_eq!((state.rss_mb, state.threads, state.maps), (2, 36, 3));
        assert_eq!(state.files.total, 3);
        assert_eq!(state.files.dmabuf_bytes, 8 << 20);

        // The main thread's stack isn't repeated when that is what crashed.
        let main = parse_coredump(&coredump_json(100), 100).unwrap();
        assert_eq!(main.frames.len(), 1);
        assert!(main.main_frames.is_empty());
        assert_eq!(parse_coredump("not json", 100), None);
    }

    #[test]
    fn the_crash_report_names_the_signal_and_stays_within_bounds() {
        let note = CrashNote {
            pid: Some(100),
            at: 1_000,
            ran_secs: Some(1_530),
        };
        let mut dump = parse_coredump(&coredump_json(105), 100).unwrap();
        dump.frames = vec!["#0 f (lib + 0x1)".into(); 60];
        dump.main_frames = vec!["#0 g (lib + 0x2)".into(); 60];
        let (message, details) = crash_report(&note, Lookup::Found(Box::new(dump)));
        assert_eq!(
            message,
            "webview: the web process crashed with SIGSEGV in thread SkiaGPUWorker"
        );
        assert_eq!(details.signal.as_deref(), Some("SIGSEGV"));
        assert_eq!(details.duration_secs, Some(1_530));
        // The moment of the crash, not of the note made after it.
        assert!(details.output[0].ends_with("ended at 1970-01-01T00:16:30Z"));
        assert!(details.output.len() <= incidents::MAX_OUTPUT_LINES);

        let (message, details) = crash_report(&note, Lookup::Missing("Because.".into()));
        assert!(message.contains("without a crash record"));
        assert_eq!(details.signal, None);
        assert!(details.output.contains(&"Because.".to_string()));
    }

    #[test]
    fn telling_journal_lines_are_kept_once() {
        let text = "\
2026-12-22T10:00:00+01:00 kernel: NVRM: Xid (PCI:0000:01:00): 31, pid=100
2026-12-22T10:00:01+01:00 kernel: NVRM: Xid (PCI:0000:01:00): 31, pid=100
2026-12-22T10:00:02+01:00 podman[1]: container healthy
2026-12-22T10:00:03+01:00 systemd-coredump[5]: Process 100 (WebKitWebProces) dumped core.
                          #0 webkit (libwebkit2gtk)
2026-12-22T10:00:04+01:00 launcher[9]: Failed to create GBM buffer of size 1920x1080
";
        let lines = journal_lines(text, 10);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[0].starts_with("2026-12-22T10:00:01"));
        assert!(lines[1].contains("GBM buffer"));
        assert_eq!(journal_lines(text, 1).len(), 1);
    }

    #[test]
    fn a_crash_note_survives_the_restart() {
        let dir = tempfile::tempdir().unwrap();
        let at = UNIX_EPOCH + secs(1_700_000_000);
        note_crash(dir.path(), Some(7), at, Some(secs(1500)));
        let json = std::fs::read(dir.path().join(CRASH_FILE)).unwrap();
        assert_eq!(
            serde_json::from_slice::<CrashNote>(&json).unwrap(),
            CrashNote {
                pid: Some(7),
                at: 1_700_000_000,
                ran_secs: Some(1500)
            }
        );
    }
}
