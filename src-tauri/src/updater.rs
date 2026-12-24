// SPDX-License-Identifier: GPL-3.0-or-later
//! Auto-update plumbing for SideLauncher.
//!
//! The updater is config-driven: `updater.enabled` toggles the automatic
//! check on launch, and `updater.channel` (`stable` or `prerelease`)
//! picks which manifest URL to follow.
//!
//! - **Stable** channel: `https://github.com/SideQuestBar/launcher/releases/latest/download/latest.json`
//! - GitHub's `releases/latest` alias resolves to the most recent
//!   non-prerelease release, and the release workflow uploads a `latest.json`
//!   manifest alongside the AppImage.
//! - **Prerelease** channel: `https://github.com/SideQuestBar/launcher/releases/download/rolling-prerelease/latest.json`
//! - the pre-release workflow keeps a fixed `rolling-prerelease` release
//!   that's recreated on every push to `master`, so the URL is stable while
//!   the underlying tag rotates.
//!
//! The plugin is registered in both dev and release builds for compile
//! simplicity, but the auto-check is gated on `updater.enabled` - which
//! defaults to `false`. A dev build with the default placeholder public
//! key would refuse to install anything anyway, so leaving the plugin
//! mounted is harmless.
//!
//! ## Never interrupt a session
//!
//! Installing swaps the AppImage out from under the running process and
//! applying it needs a restart, so nothing happens while a game is running
//! (or starting, or its saves are still being put away) or a web page is open:
//! the check is skipped entirely and retried on the next boot. If a game
//! starts *during* a download the install still completes, but the restart
//! is skipped - the new version takes effect the next time the launcher
//! starts rather than throwing the player out of their session and
//! orphaning the game process.
//!
//! ## On demand
//!
//! [`LauncherUpdates`] also looks for a version and installs it when asked
//! (MQTT `cmd/check_launcher_update` / `cmd/launcher_update`), whatever
//! `updater.enabled` says. An installation asked for never restarts the
//! launcher: the new version waits (`installedVersion` in the status report)
//! for `cmd/restart` or the next start.

use crate::config::{UpdateChannel, UpdaterConfig};
use crate::game_process::GameProcessManager;
use crate::remote::saves::Saves;
use crate::util::lock_or_recover;
use serde::Serialize;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::Manager;

pub const STABLE_ENDPOINT: &str =
    "https://github.com/SideQuestBar/launcher/releases/latest/download/latest.json";
pub const PRERELEASE_ENDPOINT: &str =
    "https://github.com/SideQuestBar/launcher/releases/download/rolling-prerelease/latest.json";

/// How often a download's progress goes into the status report.
const PROGRESS_EVERY: Duration = Duration::from_secs(2);
/// Without a limit a connection that went silent would leave the station
/// "checking" or "downloading", and refusing any other update, until its next
/// start.
const CHECK_TIMEOUT: Duration = Duration::from_secs(30);
/// For the whole download, on a slow connection.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(60 * 60);
const MAX_TEXT_CHARS: usize = 600;

/// Returns the manifest URL for the configured channel.
pub fn endpoint_for(channel: UpdateChannel) -> &'static str {
    match channel {
        UpdateChannel::Stable => STABLE_ENDPOINT,
        UpdateChannel::Prerelease => PRERELEASE_ENDPOINT,
    }
}

/// Turns "what does the launcher state say?" into the go/no-go decision.
/// `None` means the state wasn't readable at all; `AppState` is managed
/// before [`LauncherUpdates::spawn_auto_check`] is called, so that shouldn't
/// happen - and if it does, the safe answer is to leave the running system
/// alone.
fn must_not_disturb(game_running: Option<bool>) -> bool {
    game_running.unwrap_or(true)
}

/// A game is running or being started, or has ended and its saves are still
/// being put away.
fn busy(games: &GameProcessManager, saves: &Saves) -> bool {
    games.is_running_or_launching() || saves.is_mounted()
}

/// Whether the updater must keep its hands off the install / restart.
fn game_is_running(app: &tauri::AppHandle) -> bool {
    let state = app.try_state::<crate::AppState>();
    if state.is_none() {
        log::warn!("updater: launcher state unavailable, assuming a game may be running");
    }
    must_not_disturb(state.map(|s| busy(&s.game_process, &s.saves)))
}

/// Whether a restart nobody asked for would interrupt somebody: a game, or the
/// web page on the screen.
fn station_in_use(app: &tauri::AppHandle) -> bool {
    game_is_running(app) || crate::browser::pid().is_some()
}

/// Puts a downloaded AppImage in the place of the one at `path`. Used instead
/// of the plugin's `install`, which moves the old file away and then writes to
/// `path`: a power cut leaves no launcher, or half of one. Here `path` is the
/// old launcher until the new one is complete and on the disk.
fn replace_appimage(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::{ErrorKind, Write};
    use std::os::unix::fs::{fchown, MetadataExt, PermissionsExt};

    if !bytes.starts_with(b"\x7fELF") {
        return Err("the update is not an AppImage".into());
    }
    // The file behind a symlink, not the link.
    let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(format!("{} is not a file", path.display()));
    };
    let old = path.metadata().ok();
    // Always the same name: updates that were cut off don't pile up.
    let new = folder.join(format!(".{}.new", name.to_string_lossy()));
    let replace = || -> std::io::Result<()> {
        match std::fs::remove_file(&new) {
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        let mut file = std::fs::File::create_new(&new)?;
        file.write_all(bytes)?;
        if let Some(old) = &old {
            // Refused for somebody else's file: then it becomes ours.
            let _ = fchown(&file, Some(old.uid()), Some(old.gid()));
        }
        let mode = old.map_or(0o755, |m| m.mode() & 0o777);
        file.set_permissions(std::fs::Permissions::from_mode(mode))?;
        file.sync_all()?;
        std::fs::rename(&new, &path)
    };
    replace().map_err(|e| {
        let _ = std::fs::remove_file(&new);
        format!("cannot write in {}: {e}", folder.display())
    })?;
    crate::remote::model::fsync_dir(folder);
    Ok(())
}

fn clip(text: &str) -> String {
    text.chars().take(MAX_TEXT_CHARS).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Activity {
    Idle,
    Checking,
    Downloading,
    Installing,
}

/// A version newer than the running one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Available {
    pub version: String,
    pub notes: Option<String>,
}

/// `launcherUpdate` in the status report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub channel: UpdateChannel,
    /// `updater.enabled`: the launcher looks and installs at every start.
    pub auto: bool,
    /// The last check that got an answer, in this run of the launcher.
    pub checked_at: Option<String>,
    pub check_error: Option<String>,
    pub available: Option<Available>,
    pub activity: Activity,
    pub downloaded_bytes: u64,
    /// `None` when the server didn't say.
    pub total_bytes: Option<u64>,
    pub install_error: Option<String>,
    /// Installed, and running once the launcher restarts.
    pub installed_version: Option<String>,
}

impl Report {
    fn new(cfg: &UpdaterConfig) -> Self {
        Self {
            channel: cfg.channel,
            auto: cfg.enabled,
            checked_at: None,
            check_error: None,
            available: None,
            activity: Activity::Idle,
            downloaded_bytes: 0,
            total_bytes: None,
            install_error: None,
            installed_version: None,
        }
    }

    /// Claims the one job that may run. `Err` is the ack that refuses it.
    fn begin(&mut self, install: bool) -> Result<(), &'static str> {
        match self.activity {
            Activity::Idle => {}
            Activity::Checking => return Err("already checking for a launcher update"),
            Activity::Downloading | Activity::Installing => {
                return Err("a launcher update is already being installed")
            }
        }
        if install && self.installed_version.is_some() {
            return Err("already installed: restart the launcher");
        }
        self.activity = Activity::Checking;
        Ok(())
    }

    /// `next` is what the job goes on with, so nothing else can begin between.
    fn checked(&mut self, available: Option<Available>, next: Activity, now: String) {
        self.checked_at = Some(now);
        self.check_error = None;
        self.available = available;
        self.activity = next;
        if next == Activity::Downloading {
            self.downloaded_bytes = 0;
            self.total_bytes = None;
            self.install_error = None;
        }
    }

    fn check_failed(&mut self, error: &str) {
        self.check_error = Some(clip(error));
        self.activity = Activity::Idle;
    }

    fn progress(&mut self, done: u64, total: Option<u64>) {
        self.downloaded_bytes = done;
        self.total_bytes = total;
    }

    fn install_failed(&mut self, error: &str) {
        self.install_error = Some(clip(error));
        self.activity = Activity::Idle;
    }

    fn installed(&mut self, version: String) {
        self.installed_version = Some(version);
        self.available = None;
        self.activity = Activity::Idle;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Job {
    Check,
    /// Asked for: the new version waits for a restart somebody asks for.
    Install,
    /// At start (`updater.enabled`): restarts by itself unless the station is
    /// in use.
    Auto,
}

/// Handle kept in `AppState`.
pub struct LauncherUpdates {
    report: Mutex<Report>,
    changed: Mutex<Option<Box<dyn Fn() + Send>>>,
}

impl LauncherUpdates {
    pub fn new(cfg: &UpdaterConfig) -> Arc<Self> {
        Arc::new(Self {
            report: Mutex::new(Report::new(cfg)),
            changed: Mutex::new(None),
        })
    }

    pub fn report(&self) -> Report {
        lock_or_recover(&self.report).clone()
    }

    /// `f` is called whenever [`Self::report`] changed.
    pub fn on_change(&self, f: impl Fn() + Send + 'static) {
        *lock_or_recover(&self.changed) = Some(Box::new(f));
    }

    fn update<T>(&self, f: impl FnOnce(&mut Report) -> T) -> T {
        let (out, changed) = {
            let mut report = lock_or_recover(&self.report);
            let before = report.clone();
            let out = f(&mut report);
            (out, *report != before)
        };
        if changed {
            if let Some(f) = lock_or_recover(&self.changed).as_ref() {
                f();
            }
        }
        out
    }

    /// Looks for a new version now. Returns the ack of
    /// `cmd/check_launcher_update`.
    pub fn request_check(self: &Arc<Self>, app: &tauri::AppHandle) -> (bool, &'static str) {
        self.start(app, Job::Check, "checking for a launcher update")
    }

    /// Downloads and installs the newest version, without restarting. Returns
    /// the ack of `cmd/launcher_update`.
    pub fn request_install(self: &Arc<Self>, app: &tauri::AppHandle) -> (bool, &'static str) {
        if game_is_running(app) {
            return (false, "a game is running - try again once it ended");
        }
        self.start(app, Job::Install, "installing the launcher update")
    }

    fn start(
        self: &Arc<Self>,
        app: &tauri::AppHandle,
        job: Job,
        ack: &'static str,
    ) -> (bool, &'static str) {
        if let Err(refused) = self.update(|r| r.begin(job != Job::Check)) {
            return (false, refused);
        }
        let (this, app) = (Arc::clone(self), app.clone());
        tauri::async_runtime::spawn(async move { this.run(app, job).await });
        (true, ack)
    }

    /// Waits `check_delay_secs` after launcher boot, then looks for a new
    /// version and installs it. Only runs when `updater.enabled` is true.
    /// Errors are logged but never panic - auto-update is best-effort and
    /// must never break the launcher boot path.
    ///
    /// Present in both dev and release builds; the only gate is the
    /// `updater.enabled` config flag (see the module doc).
    pub fn spawn_auto_check(self: &Arc<Self>, app: tauri::AppHandle, cfg: UpdaterConfig) {
        if !cfg.enabled {
            log::info!("updater: auto-check disabled in config (updater.enabled = false)");
            return;
        }
        let delay = Duration::from_secs(cfg.check_delay_secs as u64);
        log::info!(
            "updater: auto-check enabled, channel={:?}, endpoint={}, delay={}s",
            cfg.channel,
            endpoint_for(cfg.channel),
            cfg.check_delay_secs
        );
        let this = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(delay).await;
            if station_in_use(&app) {
                log::info!("updater: the station is in use - not checking until the next start");
                return;
            }
            match this.update(|r| r.begin(true)) {
                Ok(()) => this.run(app, Job::Auto).await,
                Err(busy) => log::info!("updater: auto-check skipped ({busy})"),
            }
        });
    }

    /// The job [`Report::begin`] claimed.
    async fn run(&self, app: tauri::AppHandle, job: Job) {
        let channel = self.report().channel;
        let update = match find(&app, channel).await {
            Ok(update) => update,
            Err(e) => {
                log::warn!("updater: check failed: {e}");
                self.update(|r| r.check_failed(&e));
                return;
            }
        };
        let available = update.as_ref().map(|u| Available {
            version: u.version.clone(),
            notes: u.body.as_deref().map(clip).filter(|n| !n.is_empty()),
        });
        // A game can have started since the launcher began waiting.
        let held = job == Job::Auto && station_in_use(&app);
        let update = update.filter(|_| job != Job::Check && !held);
        let next = match update {
            Some(_) => Activity::Downloading,
            None => Activity::Idle,
        };
        match &available {
            Some(a) if held => log::info!(
                "updater: update available ({}) but the station is in use - \
                 skipping until the next launcher start",
                a.version
            ),
            Some(a) => log::info!("updater: update available ({})", a.version),
            None => log::info!("updater: no update available"),
        }
        self.update(|r| r.checked(available, next, crate::remote::model::now_iso()));
        let Some(mut update) = update else { return };
        update.timeout = Some(DOWNLOAD_TIMEOUT);

        log::info!(
            "updater: downloading {} → {}…",
            update.current_version,
            update.version
        );
        let mut done: u64 = 0;
        let mut size = None;
        let mut reported = Instant::now();
        let downloaded = update
            .download(
                |chunk, total| {
                    done += chunk as u64;
                    size = total;
                    if reported.elapsed() >= PROGRESS_EVERY {
                        reported = Instant::now();
                        self.update(|r| r.progress(done, total));
                    }
                },
                || {},
            )
            .await;
        let bytes = match downloaded {
            Ok(bytes) => bytes,
            Err(e) => {
                log::error!("updater: download failed: {e}");
                self.update(|r| r.install_failed(&e.to_string()));
                return;
            }
        };
        log::info!("updater: download complete, applying");
        self.update(|r| {
            r.progress(done, size);
            r.activity = Activity::Installing;
        });
        if let Err(e) = install(&app, bytes).await {
            log::error!("updater: install failed: {e}");
            self.update(|r| r.install_failed(&e));
            return;
        }
        self.update(|r| r.installed(update.version.clone()));
        if job != Job::Auto {
            log::info!("updater: update applied - it runs once the launcher restarts");
            return;
        }
        // A game can have started or a page been opened while the download
        // ran. The new AppImage is already in place, so drop the restart
        // rather than killing the session - it applies on the next start.
        if station_in_use(&app) {
            log::info!(
                "updater: update applied, but somebody uses the station by now - \
                 it will take effect on the next launcher start"
            );
            return;
        }
        log::info!("updater: update applied - relaunching");
        // Refuses launches from here on, and closes what started just now.
        if let Some(state) = app.try_state::<crate::AppState>() {
            state.effects.restart_launcher();
        }
    }
}

/// `bytes` come from the plugin's `download`, which checked their signature.
async fn install(app: &tauri::AppHandle, bytes: Vec<u8>) -> Result<(), String> {
    // What a restart runs.
    let path = tauri::process::current_binary(&app.env()).map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || replace_appimage(&path, &bytes))
        .await
        .map_err(|e| e.to_string())?
}

/// Asks the channel's manifest for a version newer than this one.
async fn find(
    app: &tauri::AppHandle,
    channel: UpdateChannel,
) -> Result<Option<tauri_plugin_updater::Update>, String> {
    use tauri_plugin_updater::UpdaterExt;

    let endpoint = url::Url::parse(endpoint_for(channel)).map_err(|e| e.to_string())?;
    let updater = app
        .updater_builder()
        .timeout(CHECK_TIMEOUT)
        .endpoints(vec![endpoint])
        .map_err(|e| e.to_string())?
        .build()
        .map_err(|e| e.to_string())?;
    updater.check().await.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::RunnersConfig;
    use crate::memory_cards::MemoryCards;
    use crate::playtime::PlaytimeStore;
    use crate::remote::model::RemotePaths;
    use crate::remote::uploads::Uploads;
    use std::collections::HashMap;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    fn report() -> Report {
        Report::new(&UpdaterConfig::default())
    }

    fn available(version: &str) -> Option<Available> {
        Some(Available {
            version: version.into(),
            notes: None,
        })
    }

    #[test]
    fn one_job_at_a_time() {
        let mut r = report();
        assert_eq!(r.begin(false), Ok(()));
        assert_eq!(r.activity, Activity::Checking);
        assert_eq!(
            r.begin(false),
            Err("already checking for a launcher update")
        );
        r.checked(available("2.0.0"), Activity::Downloading, "now".into());
        assert_eq!(
            r.begin(true),
            Err("a launcher update is already being installed")
        );
    }

    #[test]
    fn a_check_reports_what_it_found_and_frees_the_slot() {
        let mut r = report();
        r.begin(false).unwrap();
        r.check_failed("offline");
        assert_eq!(r.check_error.as_deref(), Some("offline"));
        assert_eq!(r.checked_at, None);

        r.begin(false).unwrap();
        r.checked(available("2.0.0"), Activity::Idle, "now".into());
        assert_eq!(r.check_error, None);
        assert_eq!(r.checked_at.as_deref(), Some("now"));
        assert_eq!(r.available, available("2.0.0"));
        assert_eq!(r.begin(true), Ok(()));
    }

    #[test]
    fn an_installed_version_waits_for_the_restart() {
        let mut r = report();
        r.begin(true).unwrap();
        r.checked(available("2.0.0"), Activity::Downloading, "now".into());
        r.progress(10, Some(40));
        assert_eq!((r.downloaded_bytes, r.total_bytes), (10, Some(40)));
        r.installed("2.0.0".into());
        assert_eq!(r.activity, Activity::Idle);
        assert_eq!(r.available, None);
        assert_eq!(r.installed_version.as_deref(), Some("2.0.0"));
        // Nothing to install twice, but looking again is fine.
        assert_eq!(
            r.begin(true),
            Err("already installed: restart the launcher")
        );
        assert_eq!(r.begin(false), Ok(()));
    }

    #[test]
    fn a_failed_installation_can_be_tried_again() {
        let mut r = report();
        r.begin(true).unwrap();
        r.checked(available("2.0.0"), Activity::Downloading, "now".into());
        r.progress(10, None);
        r.install_failed("signature mismatch");
        assert_eq!(r.install_error.as_deref(), Some("signature mismatch"));
        assert_eq!(r.available, available("2.0.0"));

        r.begin(true).unwrap();
        r.checked(available("2.0.0"), Activity::Downloading, "later".into());
        assert_eq!(r.install_error, None);
        assert_eq!((r.downloaded_bytes, r.total_bytes), (0, None));
    }

    #[test]
    fn the_report_uses_the_protocols_names() {
        let mut r = report();
        r.installed("2.0.0".into());
        let json = serde_json::to_value(&r).unwrap();
        assert_eq!(json["channel"], "stable");
        assert_eq!(json["auto"], false);
        assert_eq!(json["activity"], "idle");
        assert_eq!(json["installedVersion"], "2.0.0");
        assert_eq!(json["downloadedBytes"], 0);
        assert!(json["totalBytes"].is_null());
    }

    #[test]
    fn endpoint_for_stable_points_at_latest_alias() {
        assert!(endpoint_for(UpdateChannel::Stable).contains("releases/latest/download"));
    }

    #[test]
    fn endpoint_for_prerelease_points_at_rolling_tag() {
        assert!(endpoint_for(UpdateChannel::Prerelease).contains("rolling-prerelease"));
    }

    // The updater must never swap the AppImage or restart the process while
    // someone is playing - that dumps the player out and orphans the game.
    #[test]
    fn must_not_disturb_blocks_while_a_game_runs() {
        assert!(must_not_disturb(Some(true)));
    }

    #[test]
    fn must_not_disturb_allows_the_update_on_an_idle_launcher() {
        assert!(!must_not_disturb(Some(false)));
    }

    #[test]
    fn must_not_disturb_fails_safe_when_the_state_is_unreadable() {
        assert!(must_not_disturb(None));
    }

    // Between "launch" and the running game (saves are fetched, the countdown
    // is over) and while an ended game's saves are put away, `is_running` says
    // no: a restart then would lose the launch or the save.
    #[test]
    fn a_launch_being_prepared_counts_as_busy() {
        let dir = tempfile::tempdir().unwrap();
        let playtime = PlaytimeStore::load(dir.path().join("playtime.json"));
        let games = GameProcessManager::new(Arc::new(playtime));
        let paths = RemotePaths::new(dir.path(), &dir.path().join("games"));
        let uploads = Uploads::new(&paths);
        let cards = MemoryCards::new(dir.path(), &RunnersConfig::default());
        let saves = Saves::new(paths, false, uploads, cards, HashMap::new());
        assert!(!busy(&games, &saves));
        let mut during = None;
        let _ = games.launch_exclusive(
            || {
                during = Some((games.is_running(), busy(&games, &saves)));
                Err(crate::types::LauncherError::AlreadyRunning)
            },
            || Ok(()),
            || {},
        );
        assert_eq!(during, Some((false, true)));
        assert!(!busy(&games, &saves));
    }

    const OLD: &[u8] = b"\x7fELF the old launcher";
    const NEW: &[u8] = b"\x7fELF the new launcher, a bit longer";

    fn installed(mode: u32) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("launcher.AppImage");
        std::fs::write(&path, OLD).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        (dir, path)
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn mode(path: &Path) -> u32 {
        path.metadata().unwrap().permissions().mode() & 0o7777
    }

    #[test]
    fn a_new_appimage_takes_the_place_and_the_mode_of_the_old_one() {
        for wanted in [0o755, 0o700, 0o555] {
            let (dir, path) = installed(wanted);
            replace_appimage(&path, NEW).unwrap();
            assert_eq!(std::fs::read(&path).unwrap(), NEW);
            assert_eq!(mode(&path), wanted);
            assert_eq!(names(dir.path()), ["launcher.AppImage"]);
        }
    }

    #[test]
    fn a_deleted_appimage_comes_back_executable() {
        let (_dir, path) = installed(0o755);
        std::fs::remove_file(&path).unwrap();
        replace_appimage(&path, NEW).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), NEW);
        assert_eq!(mode(&path), 0o755);
    }

    #[test]
    fn what_an_update_cut_off_by_a_power_cut_left_is_no_obstacle() {
        let (dir, path) = installed(0o555);
        let left = dir.path().join(".launcher.AppImage.new");
        std::fs::write(&left, b"\x7fELF half").unwrap();
        std::fs::set_permissions(&left, std::fs::Permissions::from_mode(0o555)).unwrap();
        replace_appimage(&path, NEW).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), NEW);
        assert_eq!(names(dir.path()), ["launcher.AppImage"]);
    }

    #[test]
    fn an_installation_that_fails_leaves_the_old_launcher() {
        let (dir, path) = installed(0o755);
        let error = replace_appimage(&path, b"<html>not an AppImage").unwrap_err();
        assert_eq!(error, "the update is not an AppImage");
        assert_eq!(std::fs::read(&path).unwrap(), OLD);

        // Something in the way of the new file.
        std::fs::create_dir(dir.path().join(".launcher.AppImage.new")).unwrap();
        let error = replace_appimage(&path, NEW).unwrap_err();
        let folder = dir.path().canonicalize().unwrap();
        assert!(
            error.starts_with(&format!("cannot write in {}: ", folder.display())),
            "{error}"
        );
        assert_eq!(std::fs::read(&path).unwrap(), OLD);
        assert_eq!(mode(&path), 0o755);
    }

    #[test]
    fn an_appimage_behind_a_link_is_replaced_and_the_link_kept() {
        let (dir, path) = installed(0o755);
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        replace_appimage(&link, NEW).unwrap();
        assert_eq!(std::fs::read_link(&link).unwrap(), path);
        assert_eq!(std::fs::read(&path).unwrap(), NEW);
    }

    #[test]
    fn endpoints_target_the_canonical_repo() {
        assert!(STABLE_ENDPOINT.contains("SideQuestBar/launcher"));
        assert!(PRERELEASE_ENDPOINT.contains("SideQuestBar/launcher"));
    }
}
