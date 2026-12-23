// SPDX-License-Identifier: GPL-3.0-or-later
//! Updates of the operating system (`systemUpdates:` in config.yaml): how many
//! are pending, and installing them - when an admin asks (MQTT
//! `cmd/system_update`) or by itself inside a time window.
//!
//! Counting ([`check`]) needs no privileges. Installing does, and the launcher
//! has none: `scripts/system-updates.sh`, set up once by root, provides fixed
//! systemd services the kiosk user may start - one downloads the updates, one
//! reboots into systemd's offline update mode, where a third installs them
//! with nothing else running and reboots back. It leaves its progress in
//! [`HELPER_STATE`].
//!
//! The `system-updates` thread owns all of it. It never takes the machine away
//! from a player: the reboot waits for the game being played to end, and the
//! automatic one also for nobody having touched a controller for a while.

pub mod check;

use crate::config::{Day, SystemUpdateMode, SystemUpdatesConfig};
use crate::util::lock_or_recover;
use check::{Family, Package, Pending};
use chrono::{DateTime, Datelike, Local, NaiveDateTime, SecondsFormat, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const DOWNLOAD_UNIT: &str = "sidelauncher-update-download.service";
const APPLY_UNIT: &str = "sidelauncher-update-apply.service";
const UNIT_DIR: &str = "/etc/systemd/system";
const HELPER_STATE: &str = "/var/lib/sidelauncher/system-update.state";
const OFFLINE_LINK: &str = "/system-update";

/// Leaves the boot (network, first sync) alone.
const FIRST_CHECK_AFTER: chrono::Duration = chrono::Duration::minutes(2);
/// A check that failed or was put off (a game is running).
const RETRY_CHECK_AFTER: chrono::Duration = chrono::Duration::minutes(30);
const TICK: Duration = Duration::from_secs(60);
/// While downloaded updates wait for the game being played to end.
const TICK_WAITING: Duration = Duration::from_secs(10);
/// The automatic installation leaves a cabinet alone that was just used.
const QUIET_FOR: chrono::Duration = chrono::Duration::minutes(5);
/// The machine should long be down by then.
const REBOOT_WITHIN: chrono::Duration = chrono::Duration::minutes(5);
/// Package names sent to the platform; the count is always the full one.
const MAX_REPORTED_PACKAGES: usize = 300;
const MAX_TEXT_CHARS: usize = 600;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Activity {
    Idle,
    Downloading,
    /// Downloaded; the reboot waits for the machine to be free.
    Waiting,
    /// The machine is about to go down.
    Installing,
}

/// How the last installation went.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub finished_at: String,
    pub ok: bool,
    pub packages: usize,
    pub error: Option<String>,
    /// It went through, but something needs a look (a driver wasn't built).
    pub warning: Option<String>,
}

/// `systemUpdates` in the status report.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub mode: SystemUpdateMode,
    /// `None`: this distro isn't supported.
    pub distro: Option<Family>,
    /// `scripts/system-updates.sh` is set up on this machine.
    pub can_install: bool,
    pub checked_at: Option<String>,
    pub check_error: Option<String>,
    /// `None` until the first check.
    pub count: Option<usize>,
    pub security: Option<usize>,
    pub packages: Vec<Package>,
    pub activity: Activity,
    pub last_run: Option<Run>,
}

/// `<appdata>/system-updates.json`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Saved {
    checked_at: Option<DateTime<Utc>>,
    count: Option<usize>,
    security: Option<usize>,
    packages: Vec<Package>,
    last_run: Option<Run>,
    /// `started` of the helper's run `last_run` is about: one is taken once.
    seen_run: Option<i64>,
    /// Start of the window the last automatic installation was tried in: one
    /// try per window, so a failing update can't reboot the machine all night.
    tried_window: Option<NaiveDateTime>,
}

/// What the root helper wrote ([`HELPER_STATE`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HelperState {
    pub phase: String,
    pub started: Option<i64>,
    pub finished: Option<i64>,
    pub packages: usize,
    pub error: Option<String>,
    pub warning: Option<String>,
}

fn parse_helper_state(text: &str) -> HelperState {
    let field = |name: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(name)?.strip_prefix('='))
            .map(str::trim)
            .filter(|v| !v.is_empty())
    };
    let clipped = |name: &str| field(name).map(|v| v.chars().take(MAX_TEXT_CHARS).collect());
    HelperState {
        phase: field("phase").unwrap_or_default().to_string(),
        started: field("started").and_then(|v| v.parse().ok()),
        finished: field("finished").and_then(|v| v.parse().ok()),
        packages: field("packages").and_then(|v| v.parse().ok()).unwrap_or(0),
        error: clipped("error"),
        warning: clipped("warning"),
    }
}

/// What the thread needs from the machine and the launcher; a trait so the
/// schedule can be tested without either.
pub trait Machine: Send {
    fn now(&self) -> DateTime<Local>;
    fn family(&self) -> Option<Family>;
    fn can_install(&self) -> bool;
    fn pending(&self, family: Family) -> Result<Pending, String>;
    /// Runs one of the helper's services to its end. An error only says that
    /// `systemctl` failed; [`Self::helper_state`] says what happened.
    fn start(&self, unit: &str) -> Result<(), String>;
    fn helper_state(&self) -> Option<HelperState>;
    /// An offline update is armed: the next boot installs it.
    fn armed(&self) -> bool;
    fn playing(&self) -> bool;
    fn last_input(&self) -> DateTime<Utc>;
    /// Tells whoever stands there that the machine is about to restart.
    fn announce(&self);
    /// Runs `f` with launches held off and the screen locked, unless a game
    /// is being played. Returns whether it ran.
    fn while_free(&self, f: &mut dyn FnMut()) -> bool;
    /// Ends the lock [`Self::while_free`] set, not one somebody gave before it
    /// or since.
    fn unlock(&self);
}

enum Command {
    Install,
    Check,
    /// The config changed.
    Wake,
}

/// Handle kept in `AppState`.
pub struct SystemUpdates {
    tx: Mutex<Sender<Command>>,
    config: Mutex<SystemUpdatesConfig>,
    report: Mutex<Report>,
    changed: Mutex<Option<Box<dyn Fn() + Send>>>,
}

impl SystemUpdates {
    /// `app_data_dir` keeps the last check and the last run across restarts.
    /// Nothing happens before [`Worker::spawn`].
    pub fn new(
        config: SystemUpdatesConfig,
        app_data_dir: &Path,
        machine: Box<dyn Machine>,
    ) -> (Arc<Self>, Worker) {
        let (tx, rx) = mpsc::channel();
        let path = app_data_dir.join("system-updates.json");
        let saved = match crate::remote::model::read_json::<Saved>(&path) {
            Ok(saved) => saved.unwrap_or_default(),
            Err(e) => {
                log::warn!("system updates: {e} - starting afresh");
                Saved::default()
            }
        };
        let family = machine.family();
        let this = Arc::new(Self {
            tx: Mutex::new(tx),
            report: Mutex::new(Report {
                mode: config.mode,
                distro: family,
                can_install: machine.can_install(),
                checked_at: None,
                check_error: None,
                count: None,
                security: None,
                packages: Vec::new(),
                activity: Activity::Idle,
                last_run: None,
            }),
            config: Mutex::new(config),
            changed: Mutex::new(None),
        });
        let worker = Worker {
            next_check: machine.now().with_timezone(&Utc) + FIRST_CHECK_AFTER,
            rx,
            shared: Arc::clone(&this),
            machine,
            family,
            path,
            saved,
            check_error: None,
            stage: Stage::Idle,
        };
        worker.publish(Activity::Idle);
        (this, worker)
    }

    pub fn report(&self) -> Report {
        lock_or_recover(&self.report).clone()
    }

    /// `f` is called whenever [`Self::report`] changed.
    pub fn on_change(&self, f: impl Fn() + Send + 'static) {
        *lock_or_recover(&self.changed) = Some(Box::new(f));
    }

    /// Takes effect right away: the schedule needs no launcher restart.
    pub fn set_config(&self, config: SystemUpdatesConfig) {
        {
            let mut current = lock_or_recover(&self.config);
            if *current == config {
                return;
            }
            *current = config;
        }
        let _ = lock_or_recover(&self.tx).send(Command::Wake);
    }

    /// Looks for updates now. Returns the ack of `cmd/check_updates`.
    pub fn request_check(&self) -> (bool, &'static str) {
        if self.report().distro.is_none() {
            return (
                false,
                "system updates are not supported on this distribution",
            );
        }
        match lock_or_recover(&self.tx).send(Command::Check) {
            Ok(()) => (true, "checking for updates"),
            Err(_) => (false, "the update thread is not running"),
        }
    }

    /// Downloads the updates, then reboots to install them as soon as no game
    /// is being played. Returns the ack of `cmd/system_update`.
    pub fn request_install(&self) -> (bool, &'static str) {
        let report = self.report();
        if report.distro.is_none() {
            return (
                false,
                "system updates are not supported on this distribution",
            );
        }
        if !report.can_install {
            return (
                false,
                "not set up on this machine: run scripts/system-updates.sh there once",
            );
        }
        if report.activity != Activity::Idle {
            return (true, "already updating");
        }
        match lock_or_recover(&self.tx).send(Command::Install) {
            Ok(()) => (
                true,
                "downloading the updates - the station restarts to install them",
            ),
            Err(_) => (false, "the update thread is not running"),
        }
    }
}

fn check_interval(cfg: &SystemUpdatesConfig) -> chrono::Duration {
    chrono::Duration::hours(i64::from(cfg.check_interval_hours.clamp(1, 720)))
}

/// The start of the window `now` is in, if it is in one.
fn window_start(now: NaiveDateTime, cfg: &SystemUpdatesConfig) -> Option<NaiveDateTime> {
    let (from, to) = (cfg.from.0, cfg.to.0);
    let day = if from < to {
        (now.time() >= from && now.time() < to).then(|| now.date())
    } else if now.time() >= from {
        // Past midnight, or - with both the same - the whole day.
        Some(now.date())
    } else if now.time() < to {
        now.date().pred_opt()
    } else {
        None
    }?;
    cfg.days
        .contains(&Day::from(day.weekday()))
        .then(|| day.and_time(from))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Trigger {
    Asked,
    /// In the window that started then.
    Window(NaiveDateTime),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Idle,
    /// Downloaded, waiting for the machine to be free.
    Ready(Trigger),
    /// Asked to reboot at that time.
    Rebooting(DateTime<Utc>),
}

/// The `system-updates` thread.
pub struct Worker {
    rx: mpsc::Receiver<Command>,
    shared: Arc<SystemUpdates>,
    machine: Box<dyn Machine>,
    family: Option<Family>,
    path: PathBuf,
    saved: Saved,
    check_error: Option<String>,
    next_check: DateTime<Utc>,
    stage: Stage,
}

fn iso(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Millis, true)
}

impl Worker {
    /// Called once `AppState` and the remote module are up: how the last
    /// installation ended is the first thing it reports.
    pub fn spawn(self) {
        let spawned = std::thread::Builder::new()
            .name("system-updates".into())
            .spawn(move || self.run());
        if let Err(e) = spawned {
            log::error!("system updates: cannot start the thread: {e}");
        }
    }

    fn now(&self) -> DateTime<Utc> {
        self.machine.now().with_timezone(&Utc)
    }

    fn run(mut self) {
        self.take_result();
        loop {
            let tick = match self.stage {
                Stage::Ready(_) => TICK_WAITING,
                _ => TICK,
            };
            let command = match self.rx.recv_timeout(tick) {
                Ok(command) => Some(command),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            self.step(command);
        }
    }

    fn config(&self) -> SystemUpdatesConfig {
        lock_or_recover(&self.shared.config).clone()
    }

    fn publish(&self, activity: Activity) {
        let mode = self.config().mode;
        // Turned off, a count nobody refreshes would only mislead.
        let counted = mode != SystemUpdateMode::Off;
        let s = &self.saved;
        let report = Report {
            mode,
            distro: self.family,
            can_install: self.machine.can_install(),
            checked_at: s.checked_at.filter(|_| counted).map(iso),
            check_error: self.check_error.clone().filter(|_| counted),
            count: s.count.filter(|_| counted),
            security: s.security.filter(|_| counted),
            packages: if counted {
                s.packages
                    .iter()
                    .take(MAX_REPORTED_PACKAGES)
                    .cloned()
                    .collect()
            } else {
                Vec::new()
            },
            activity,
            last_run: s.last_run.clone(),
        };
        {
            let mut current = lock_or_recover(&self.shared.report);
            if *current == report {
                return;
            }
            *current = report;
        }
        if let Some(changed) = &*lock_or_recover(&self.shared.changed) {
            changed();
        }
    }

    fn save(&self) {
        if let Err(e) = crate::remote::model::write_json_atomic(&self.path, &self.saved) {
            log::warn!("system updates: {}: {e}", self.path.display());
        }
    }

    fn step(&mut self, command: Option<Command>) {
        let Some(family) = self.family else {
            return;
        };
        let utc = self.now();
        match self.stage {
            Stage::Rebooting(since) => {
                if utc - since > REBOOT_WITHIN {
                    self.machine.unlock();
                    self.fail("the machine did not restart".into());
                }
                return;
            }
            Stage::Ready(trigger) => {
                self.reboot_when_free(trigger);
                return;
            }
            Stage::Idle => {}
        }

        let cfg = self.config();
        match command {
            Some(Command::Install) => {
                self.install(Trigger::Asked);
                return;
            }
            Some(Command::Check) => self.next_check = utc,
            // The window may have opened, or the checks been turned on.
            Some(Command::Wake) => {
                if cfg.mode != SystemUpdateMode::Off && self.saved.checked_at.is_none() {
                    self.next_check = utc;
                }
                self.publish(Activity::Idle);
            }
            None => {}
        }
        // Planned with a clock that was ahead, and has been set right since.
        if self.next_check > utc + check_interval(&cfg) {
            self.next_check = utc;
        }
        let asked = matches!(command, Some(Command::Check));
        if (cfg.mode != SystemUpdateMode::Off || asked) && self.next_check <= utc {
            if self.machine.playing() && !asked {
                self.next_check = utc + RETRY_CHECK_AFTER;
            } else {
                self.check(family, &cfg, utc);
            }
        }
        if cfg.mode == SystemUpdateMode::Auto {
            if let Some(window) = window_start(self.machine.now().naive_local(), &cfg) {
                if self.saved.tried_window != Some(window)
                    && self.saved.count.unwrap_or(0) > 0
                    && self.machine.can_install()
                    && self.quiet(utc)
                {
                    self.saved.tried_window = Some(window);
                    self.save();
                    self.install(Trigger::Window(window));
                    return;
                }
            }
        }
        // Notices the helper being set up on a running station.
        self.publish(Activity::Idle);
    }

    fn quiet(&self, now: DateTime<Utc>) -> bool {
        !self.machine.playing() && now - self.machine.last_input() >= QUIET_FOR
    }

    fn check(&mut self, family: Family, cfg: &SystemUpdatesConfig, now: DateTime<Utc>) {
        match self.machine.pending(family) {
            Ok(found) => {
                log::info!("system updates: {} pending", found.packages.len());
                self.saved.checked_at = Some(now);
                self.saved.count = Some(found.packages.len());
                self.saved.security = found.security;
                self.saved.packages = found.packages;
                self.check_error = None;
                self.next_check = now + check_interval(cfg);
                self.save();
            }
            Err(e) => {
                log::warn!("system updates: the check failed: {e}");
                self.check_error = Some(e.chars().take(MAX_TEXT_CHARS).collect());
                self.next_check = now + RETRY_CHECK_AFTER;
            }
        }
        self.publish(Activity::Idle);
    }

    fn install(&mut self, trigger: Trigger) {
        log::info!("system updates: downloading ({trigger:?})");
        self.publish(Activity::Downloading);
        let started = self.machine.start(DOWNLOAD_UNIT);
        let state = self.machine.helper_state().unwrap_or_default();
        match (state.phase.as_str(), started) {
            ("ready", Ok(())) => {
                log::info!("system updates: {} downloaded", state.packages);
                self.stage = Stage::Ready(trigger);
                self.publish(Activity::Waiting);
                self.reboot_when_free(trigger);
            }
            ("none", Ok(())) => {
                self.saved.count = Some(0);
                self.saved.security = self.saved.security.map(|_| 0);
                self.saved.packages.clear();
                self.saved.checked_at = Some(self.now());
                self.save();
                self.publish(Activity::Idle);
            }
            ("failed", _) => {
                if !self.take_result() {
                    self.fail(state.error.unwrap_or_else(|| "the download failed".into()));
                }
            }
            (_, started) => {
                let error = started
                    .err()
                    .unwrap_or_else(|| "the download did not finish".into());
                self.fail(error);
            }
        }
    }

    fn reboot_when_free(&mut self, trigger: Trigger) {
        if let Trigger::Window(window) = trigger {
            // Too late for tonight, or no longer wanted: the packages stay
            // downloaded for the next time.
            let cfg = self.config();
            if cfg.mode != SystemUpdateMode::Auto
                || window_start(self.machine.now().naive_local(), &cfg) != Some(window)
            {
                log::info!("system updates: the window closed before the machine was free");
                self.stage = Stage::Idle;
                self.publish(Activity::Idle);
                return;
            }
            if !self.quiet(self.now()) {
                return;
            }
        }
        if self.machine.playing() {
            return;
        }
        self.machine.announce();
        let machine = &self.machine;
        let mut started = Ok(());
        let ran = machine.while_free(&mut || started = machine.start(APPLY_UNIT));
        if !ran {
            // A game was started meanwhile.
            return;
        }
        // The reboot takes the service's own job down with it, so what
        // `systemctl` says doesn't matter once the update is armed.
        let state = self.machine.helper_state().unwrap_or_default();
        if state.phase == "installing" {
            log::info!("system updates: restarting to install {}", state.packages);
            self.stage = Stage::Rebooting(self.now());
            self.publish(Activity::Installing);
            return;
        }
        self.machine.unlock();
        if !(state.phase == "failed" && self.take_result()) {
            let error = started
                .err()
                .unwrap_or_else(|| "the machine could not be restarted".into());
            self.fail(error);
        }
    }

    /// Picks up how the helper's last run ended. Returns whether there was one
    /// that wasn't known yet.
    fn take_result(&mut self) -> bool {
        let Some(state) = self.machine.helper_state() else {
            return false;
        };
        if state.started.is_none() || state.started == self.saved.seen_run {
            return false;
        }
        let error = match state.phase.as_str() {
            "done" => None,
            "failed" => Some(
                state
                    .error
                    .unwrap_or_else(|| "the update failed without a message".into()),
            ),
            // It was at it when the machine went down.
            "installing" if !self.machine.armed() => {
                Some("the installation was interrupted".to_string())
            }
            _ => return false,
        };
        self.saved.seen_run = state.started;
        let at = state
            .finished
            .and_then(|s| Utc.timestamp_opt(s, 0).single())
            .unwrap_or_else(|| self.now());
        self.finish(at, state.packages, error, state.warning);
        true
    }

    fn fail(&mut self, error: String) {
        self.finish(self.now(), 0, Some(error), None);
    }

    fn finish(
        &mut self,
        at: DateTime<Utc>,
        packages: usize,
        error: Option<String>,
        warning: Option<String>,
    ) {
        // Error level: the platform hears of these as incidents.
        match (&error, &warning) {
            (Some(e), _) => log::error!("system updates: not installed: {e}"),
            (None, Some(w)) => log::error!("system updates: installed, but {w}"),
            (None, None) => log::info!("system updates: {packages} installed"),
        }
        self.stage = Stage::Idle;
        self.saved.last_run = Some(Run {
            finished_at: iso(at),
            ok: error.is_none(),
            packages,
            error,
            warning,
        });
        // What is pending changed, or is worth a second look.
        self.next_check = self.next_check.min(self.now() + FIRST_CHECK_AFTER);
        self.save();
        self.publish(Activity::Idle);
    }
}

/// The real thing.
pub struct Station {
    pub app: tauri::AppHandle,
    pub cache: PathBuf,
    pub language: String,
    /// When the screen was locked because of us.
    pub locked: Mutex<Option<Instant>>,
}

impl Station {
    fn state(&self) -> Option<tauri::State<'_, crate::AppState>> {
        use tauri::Manager;
        self.app.try_state::<crate::AppState>()
    }

    fn tell_lock(&self, shared: &crate::mqtt_state::SharedLauncherState, locked: bool) {
        use tauri::Emitter;
        let _ = self
            .app
            .emit("lock_changed", crate::types::LockChangedPayload { locked });
        shared.trigger_publish();
    }
}

impl Machine for Station {
    fn now(&self) -> DateTime<Local> {
        Local::now()
    }

    fn family(&self) -> Option<Family> {
        check::family()
    }

    fn can_install(&self) -> bool {
        [DOWNLOAD_UNIT, APPLY_UNIT]
            .iter()
            .all(|unit| Path::new(UNIT_DIR).join(unit).exists())
    }

    fn pending(&self, family: Family) -> Result<Pending, String> {
        check::pending(family, &self.cache)
    }

    fn start(&self, unit: &str) -> Result<(), String> {
        let mut cmd = std::process::Command::new("systemctl");
        crate::util::sanitize_child_env(&mut cmd);
        let output = cmd
            .args(["--no-ask-password", "start", unit])
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|e| format!("cannot run systemctl: {e}"))?;
        if output.status.success() {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        let line = stderr.lines().next().unwrap_or("systemctl failed");
        Err(line.chars().take(MAX_TEXT_CHARS).collect())
    }

    fn helper_state(&self) -> Option<HelperState> {
        std::fs::read_to_string(HELPER_STATE)
            .ok()
            .map(|text| parse_helper_state(&text))
    }

    fn armed(&self) -> bool {
        std::fs::symlink_metadata(OFFLINE_LINK).is_ok()
    }

    fn playing(&self) -> bool {
        // Unknown means: leave the machine alone.
        self.state().is_none_or(|s| s.game_process.is_running())
    }

    fn last_input(&self) -> DateTime<Utc> {
        self.state()
            .map_or_else(Utc::now, |s| *lock_or_recover(&s.shared.last_input))
    }

    fn announce(&self) {
        let (title, body) = crate::toast::text(crate::toast::Message::SystemUpdate, &self.language);
        crate::toast::show(&crate::toast::Toast::new(title, body));
        std::thread::sleep(Duration::from_secs(5));
    }

    fn while_free(&self, f: &mut dyn FnMut()) -> bool {
        let Some(state) = self.state() else {
            return false;
        };
        state.game_process.while_idle(|| {
            // An exited game's saved files are still being put away.
            if state.saves.is_mounted() {
                return false;
            }
            if let Some(at) = state.shared.lock_for_us() {
                *lock_or_recover(&self.locked) = Some(at);
                self.tell_lock(&state.shared, true);
            }
            f();
            true
        }) == Some(true)
    }

    fn unlock(&self) {
        let ours = lock_or_recover(&self.locked).take();
        let (Some(state), Some(ours)) = (self.state(), ours) else {
            return;
        };
        if state.shared.take_back_lock(ours) {
            self.tell_lock(&state.shared, false);
        }
    }
}

#[cfg(test)]
mod tests;
