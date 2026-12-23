// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use crate::config::TimeOfDay;
use chrono::NaiveDate;
use std::sync::atomic::Ordering;
use tempfile::TempDir;

/// A machine the test controls; clones share it.
#[derive(Clone)]
struct Fake(Arc<Mutex<FakeState>>);

struct FakeState {
    now: DateTime<Local>,
    last_input: DateTime<Utc>,
    playing: bool,
    can_install: bool,
    armed: bool,
    pending: Result<Pending, String>,
    checks: usize,
    helper: Option<HelperState>,
    /// What the download service leaves behind.
    after_download: HelperState,
    /// What the apply service leaves behind.
    after_apply: HelperState,
    started: Vec<String>,
    announced: usize,
    locked: bool,
}

impl Fake {
    fn new(now: DateTime<Local>) -> Self {
        Self(Arc::new(Mutex::new(FakeState {
            now,
            last_input: now.with_timezone(&Utc) - chrono::Duration::hours(1),
            playing: false,
            can_install: true,
            armed: false,
            pending: Ok(found(3)),
            checks: 0,
            helper: None,
            after_download: helper("ready", 100),
            after_apply: helper("installing", 100),
            started: Vec::new(),
            announced: 0,
            locked: false,
        })))
    }
    fn with<T>(&self, f: impl FnOnce(&mut FakeState) -> T) -> T {
        f(&mut self.0.lock().unwrap())
    }
    fn forward(&self, by: chrono::Duration) {
        self.with(|s| s.now += by);
    }
    fn started(&self) -> Vec<String> {
        self.with(|s| s.started.clone())
    }
}

impl Machine for Fake {
    fn now(&self) -> DateTime<Local> {
        self.with(|s| s.now)
    }
    fn family(&self) -> Option<Family> {
        Some(Family::Arch)
    }
    fn can_install(&self) -> bool {
        self.with(|s| s.can_install)
    }
    fn pending(&self, _: Family) -> Result<Pending, String> {
        self.with(|s| {
            s.checks += 1;
            s.pending.clone()
        })
    }
    fn start(&self, unit: &str) -> Result<(), String> {
        self.with(|s| {
            s.started.push(unit.to_string());
            if unit == DOWNLOAD_UNIT {
                s.helper = Some(s.after_download.clone());
                Ok(())
            } else {
                s.helper = Some(s.after_apply.clone());
                // What systemctl says when the reboot cancels its job.
                Err("Job for sidelauncher-update-apply.service canceled.".into())
            }
        })
    }
    fn helper_state(&self) -> Option<HelperState> {
        self.with(|s| s.helper.clone())
    }
    fn armed(&self) -> bool {
        self.with(|s| s.armed)
    }
    fn playing(&self) -> bool {
        self.with(|s| s.playing)
    }
    fn last_input(&self) -> DateTime<Utc> {
        self.with(|s| s.last_input)
    }
    fn announce(&self) {
        self.with(|s| s.announced += 1);
    }
    fn while_free(&self, f: &mut dyn FnMut()) -> bool {
        if self.playing() {
            return false;
        }
        self.with(|s| s.locked = true);
        f();
        true
    }
    fn unlock(&self) {
        self.with(|s| s.locked = false);
    }
}

fn found(n: usize) -> Pending {
    Pending {
        packages: (0..n)
            .map(|i| Package {
                name: format!("pkg{i}"),
                from: Some("1".into()),
                to: "2".into(),
                security: false,
            })
            .collect(),
        security: None,
    }
}

fn helper(phase: &str, started: i64) -> HelperState {
    HelperState {
        phase: phase.into(),
        started: Some(started),
        packages: 3,
        ..HelperState::default()
    }
}

fn time(text: &str) -> TimeOfDay {
    TimeOfDay::try_from(text.to_string()).unwrap()
}

/// Monday 21 December 2026.
fn at(day: u32, hour: u32, minute: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2026, 12, day)
        .unwrap()
        .and_hms_opt(hour, minute, 0)
        .unwrap()
}

fn local(naive: NaiveDateTime) -> DateTime<Local> {
    Local.from_local_datetime(&naive).unwrap()
}

fn config(mode: SystemUpdateMode) -> SystemUpdatesConfig {
    SystemUpdatesConfig {
        mode,
        ..SystemUpdatesConfig::default()
    }
}

fn worker(mode: SystemUpdateMode, fake: &Fake, dir: &TempDir) -> (Arc<SystemUpdates>, Worker) {
    SystemUpdates::new(config(mode), dir.path(), Box::new(fake.clone()))
}

const MINUTE: chrono::Duration = chrono::Duration::minutes(1);

#[test]
fn the_window_is_known_by_its_start() {
    let cfg = config(SystemUpdateMode::Auto); // 04:00-07:00, every day
    assert_eq!(window_start(at(21, 3, 59), &cfg), None);
    assert_eq!(window_start(at(21, 4, 0), &cfg), Some(at(21, 4, 0)));
    assert_eq!(window_start(at(21, 6, 59), &cfg), Some(at(21, 4, 0)));
    assert_eq!(window_start(at(21, 7, 0), &cfg), None);
}

#[test]
fn a_window_past_midnight_belongs_to_the_day_it_started() {
    let cfg = SystemUpdatesConfig {
        days: vec![Day::Mon],
        from: time("23:00"),
        to: time("05:00"),
        ..config(SystemUpdateMode::Auto)
    };
    let monday = Some(at(21, 23, 0));
    assert_eq!(window_start(at(21, 23, 30), &cfg), monday);
    assert_eq!(window_start(at(22, 4, 59), &cfg), monday);
    assert_eq!(window_start(at(22, 5, 0), &cfg), None);
    // Sunday's window, and Tuesday's.
    assert_eq!(window_start(at(21, 1, 0), &cfg), None);
    assert_eq!(window_start(at(22, 23, 30), &cfg), None);
}

#[test]
fn the_same_start_and_end_is_the_whole_day() {
    let cfg = SystemUpdatesConfig {
        from: time("04:00"),
        to: time("04:00"),
        ..config(SystemUpdateMode::Auto)
    };
    assert_eq!(window_start(at(21, 4, 0), &cfg), Some(at(21, 4, 0)));
    assert_eq!(window_start(at(22, 3, 59), &cfg), Some(at(21, 4, 0)));
}

#[test]
fn helper_state_is_parsed_and_bounded() {
    let state = parse_helper_state(&format!(
        "phase=failed\nstarted=100\nfinished=160\npackages=12\nerror=error: a=b {}\nwarning=\n",
        "x".repeat(2000)
    ));
    assert_eq!(state.phase, "failed");
    assert_eq!((state.started, state.finished), (Some(100), Some(160)));
    assert_eq!(state.packages, 12);
    let error = state.error.unwrap();
    assert!(error.starts_with("error: a=b x"));
    assert_eq!(error.chars().count(), MAX_TEXT_CHARS);
    assert_eq!(state.warning, None);
    assert_eq!(parse_helper_state("junk"), HelperState::default());
}

#[test]
fn notify_counts_but_never_installs() {
    let dir = TempDir::new().unwrap();
    let fake = Fake::new(local(at(21, 4, 30)));
    let (updates, mut worker) = worker(SystemUpdateMode::Notify, &fake, &dir);
    let changes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = Arc::clone(&changes);
    updates.on_change(move || {
        counter.fetch_add(1, Ordering::SeqCst);
    });
    worker.step(None);
    assert_eq!(updates.report().count, None, "the boot is left alone");
    fake.forward(MINUTE * 3);
    worker.step(None);
    assert_eq!(updates.report().count, Some(3));
    assert_eq!(updates.report().packages.len(), 3);
    assert_eq!(changes.load(Ordering::SeqCst), 1);
    fake.forward(MINUTE);
    worker.step(None);
    assert_eq!(fake.with(|s| s.checks), 1, "not again before the interval");
    assert!(fake.started().is_empty());
}

#[test]
fn off_does_nothing_and_reports_no_count() {
    let dir = TempDir::new().unwrap();
    let fake = Fake::new(local(at(21, 4, 30)));
    let (updates, mut worker) = worker(SystemUpdateMode::Off, &fake, &dir);
    fake.forward(MINUTE * 10);
    worker.step(None);
    assert_eq!(fake.with(|s| s.checks), 0);
    assert_eq!(updates.report().count, None);
}

#[test]
fn a_running_game_puts_a_check_off() {
    let dir = TempDir::new().unwrap();
    let fake = Fake::new(local(at(21, 12, 0)));
    fake.with(|s| s.playing = true);
    let (_, mut worker) = worker(SystemUpdateMode::Notify, &fake, &dir);
    fake.forward(MINUTE * 3);
    worker.step(None);
    assert_eq!(fake.with(|s| s.checks), 0);
    fake.with(|s| s.playing = false);
    fake.forward(MINUTE * 31);
    worker.step(None);
    assert_eq!(fake.with(|s| s.checks), 1);
}

// The clock was a day ahead at boot: nothing was checked until it got there.
#[test]
fn a_clock_that_is_set_back_does_not_stop_the_checks() {
    let dir = TempDir::new().unwrap();
    let fake = Fake::new(local(at(22, 12, 0)));
    let (_, mut worker) = worker(SystemUpdateMode::Notify, &fake, &dir);
    fake.forward(-chrono::Duration::days(1));
    worker.step(None);
    assert_eq!(fake.with(|s| s.checks), 1);
    // From here on every six hours, as configured.
    fake.forward(MINUTE * 60 * 6 - MINUTE);
    worker.step(None);
    assert_eq!(fake.with(|s| s.checks), 1);
    fake.forward(MINUTE);
    worker.step(None);
    assert_eq!(fake.with(|s| s.checks), 2);
}

#[test]
fn a_failed_check_keeps_the_last_count() {
    let dir = TempDir::new().unwrap();
    let fake = Fake::new(local(at(21, 12, 0)));
    let (updates, mut worker) = worker(SystemUpdateMode::Notify, &fake, &dir);
    worker.step(Some(Command::Check));
    fake.with(|s| s.pending = Err("no network".into()));
    worker.step(Some(Command::Check));
    let report = updates.report();
    assert_eq!(report.count, Some(3));
    assert_eq!(report.check_error.as_deref(), Some("no network"));
}

#[test]
fn auto_installs_in_the_window_once_the_machine_is_quiet() {
    let dir = TempDir::new().unwrap();
    let fake = Fake::new(local(at(21, 3, 0)));
    let (updates, mut worker) = worker(SystemUpdateMode::Auto, &fake, &dir);
    fake.forward(MINUTE * 3);
    worker.step(None);
    assert_eq!(updates.report().count, Some(3));
    assert!(fake.started().is_empty(), "before the window");

    fake.forward(MINUTE * 60);
    fake.with(|s| s.last_input = s.now.with_timezone(&Utc));
    worker.step(None);
    assert!(fake.started().is_empty(), "somebody is at the controls");

    fake.forward(MINUTE * 6);
    worker.step(None);
    assert_eq!(fake.started(), [DOWNLOAD_UNIT, APPLY_UNIT]);
    assert_eq!(updates.report().activity, Activity::Installing);
    assert!(fake.with(|s| s.locked && s.announced == 1));
}

#[test]
fn a_failing_update_is_tried_once_per_window() {
    let dir = TempDir::new().unwrap();
    let fake = Fake::new(local(at(21, 4, 0)));
    fake.with(|s| {
        s.after_download = HelperState {
            error: Some("error: conflicting files".into()),
            ..helper("failed", 100)
        }
    });
    let (updates, mut first) = worker(SystemUpdateMode::Auto, &fake, &dir);
    first.step(Some(Command::Check));
    assert_eq!(fake.started(), [DOWNLOAD_UNIT]);
    let run = updates.report().last_run.expect("a run");
    assert!(!run.ok);
    assert_eq!(run.error.as_deref(), Some("error: conflicting files"));
    fake.forward(MINUTE * 5);
    first.step(None);
    assert_eq!(fake.started().len(), 1);

    // Nor after a launcher restart; but the next night.
    let (_, mut second) = worker(SystemUpdateMode::Auto, &fake, &dir);
    second.step(None);
    assert_eq!(fake.started().len(), 1);
    fake.forward(MINUTE * 60 * 24);
    second.step(None);
    assert_eq!(fake.started().len(), 2);
}

#[test]
fn auto_gives_up_when_the_window_closes_during_a_game() {
    let dir = TempDir::new().unwrap();
    let fake = Fake::new(local(at(21, 6, 50)));
    let (updates, mut worker) = worker(SystemUpdateMode::Auto, &fake, &dir);
    // Somebody starts playing while it downloads.
    worker.saved.count = Some(3);
    worker.stage = Stage::Ready(Trigger::Window(at(21, 4, 0)));
    fake.with(|s| s.playing = true);
    worker.step(None);
    assert_eq!(worker.stage, Stage::Ready(Trigger::Window(at(21, 4, 0))));
    fake.forward(MINUTE * 11);
    fake.with(|s| s.playing = false);
    worker.step(None);
    assert_eq!(worker.stage, Stage::Idle);
    assert!(fake.started().is_empty());
    assert_eq!(updates.report().activity, Activity::Idle);
}

#[test]
fn an_update_somebody_asked_for_waits_for_the_game_only() {
    let dir = TempDir::new().unwrap();
    let fake = Fake::new(local(at(21, 15, 0)));
    fake.with(|s| {
        s.playing = true;
        s.last_input = s.now.with_timezone(&Utc);
    });
    // Also with the schedule off.
    let (updates, mut worker) = worker(SystemUpdateMode::Off, &fake, &dir);
    worker.step(Some(Command::Install));
    assert_eq!(fake.started(), [DOWNLOAD_UNIT]);
    assert_eq!(updates.report().activity, Activity::Waiting);
    assert_eq!(updates.request_install(), (true, "already updating"));
    fake.with(|s| s.playing = false);
    worker.step(None);
    assert_eq!(fake.started(), [DOWNLOAD_UNIT, APPLY_UNIT]);
    assert_eq!(updates.report().activity, Activity::Installing);
}

#[test]
fn nothing_to_download_means_no_reboot() {
    let dir = TempDir::new().unwrap();
    let fake = Fake::new(local(at(21, 15, 0)));
    let (updates, mut worker) = worker(SystemUpdateMode::Notify, &fake, &dir);
    worker.step(Some(Command::Check));
    fake.with(|s| s.after_download = helper("none", 100));
    worker.step(Some(Command::Install));
    assert_eq!(fake.started(), [DOWNLOAD_UNIT]);
    assert_eq!(updates.report().count, Some(0));
    assert_eq!(updates.report().activity, Activity::Idle);
}

#[test]
fn a_reboot_that_cannot_be_armed_unlocks_the_screen() {
    let dir = TempDir::new().unwrap();
    let fake = Fake::new(local(at(21, 15, 0)));
    fake.with(|s| {
        s.after_apply = HelperState {
            error: Some("another offline update is pending".into()),
            ..helper("failed", 100)
        }
    });
    let (updates, mut worker) = worker(SystemUpdateMode::Notify, &fake, &dir);
    worker.step(Some(Command::Install));
    assert!(!fake.with(|s| s.locked));
    let run = updates.report().last_run.expect("a run");
    assert_eq!(
        run.error.as_deref(),
        Some("another offline update is pending")
    );
}

#[test]
fn a_machine_that_never_goes_down_is_given_back() {
    let dir = TempDir::new().unwrap();
    let fake = Fake::new(local(at(21, 15, 0)));
    let (updates, mut worker) = worker(SystemUpdateMode::Notify, &fake, &dir);
    worker.step(Some(Command::Install));
    assert!(fake.with(|s| s.locked));
    fake.forward(MINUTE * 6);
    worker.step(None);
    assert!(!fake.with(|s| s.locked));
    assert_eq!(updates.report().activity, Activity::Idle);
    assert!(!updates.report().last_run.expect("a run").ok);
}

#[test]
fn the_result_is_taken_once_after_the_reboot() {
    let dir = TempDir::new().unwrap();
    let fake = Fake::new(local(at(21, 5, 0)));
    fake.with(|s| {
        s.helper = Some(HelperState {
            finished: Some(1_797_889_219),
            warning: Some("drivers not built: nvidia/580".into()),
            ..helper("done", 100)
        })
    });
    let (updates, mut first) = worker(SystemUpdateMode::Notify, &fake, &dir);
    assert!(first.take_result());
    let run = updates.report().last_run.expect("a run");
    assert!(run.ok);
    assert_eq!(run.packages, 3);
    assert_eq!(run.finished_at, "2026-12-21T21:40:19.000Z");
    assert!(run.warning.is_some());

    let (updates, mut second) = worker(SystemUpdateMode::Notify, &fake, &dir);
    assert!(!second.take_result());
    assert!(updates.report().last_run.is_some(), "still shown");
}

#[test]
fn a_power_cut_during_the_installation_is_a_failure_but_an_armed_one_is_not() {
    let dir = TempDir::new().unwrap();
    let fake = Fake::new(local(at(21, 5, 0)));
    fake.with(|s| {
        s.helper = Some(helper("installing", 100));
        s.armed = true;
    });
    let (updates, mut worker) = worker(SystemUpdateMode::Notify, &fake, &dir);
    assert!(!worker.take_result());
    fake.with(|s| s.armed = false);
    assert!(worker.take_result());
    assert_eq!(
        updates.report().last_run.unwrap().error.as_deref(),
        Some("the installation was interrupted")
    );
}

#[test]
fn installing_needs_the_helper() {
    let dir = TempDir::new().unwrap();
    let fake = Fake::new(local(at(21, 4, 30)));
    fake.with(|s| s.can_install = false);
    let (updates, mut worker) = worker(SystemUpdateMode::Auto, &fake, &dir);
    worker.step(Some(Command::Check));
    assert!(fake.started().is_empty());
    assert!(!updates.request_install().0);
    // Set up while the launcher runs.
    fake.with(|s| {
        s.can_install = true;
        s.now = local(at(21, 12, 0));
    });
    worker.step(None);
    assert!(updates.request_install().0);
}

#[test]
fn a_new_schedule_is_used_without_a_restart() {
    let dir = TempDir::new().unwrap();
    let fake = Fake::new(local(at(21, 12, 0)));
    let (updates, mut worker) = worker(SystemUpdateMode::Off, &fake, &dir);
    updates.set_config(config(SystemUpdateMode::Notify));
    let command = worker.rx.try_recv().expect("a wake-up");
    worker.step(Some(command));
    assert_eq!(updates.report().mode, SystemUpdateMode::Notify);
    assert_eq!(updates.report().count, Some(3), "checked right away");
    updates.set_config(config(SystemUpdateMode::Notify));
    assert!(worker.rx.try_recv().is_err(), "unchanged");
}
