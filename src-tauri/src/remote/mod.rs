// SPDX-License-Identifier: GPL-3.0-or-later
//! Opt-in remote management by a SideQuest Launcher Web platform.
//!
//! Everything here is gated on `remote.enabled` in `config.yaml`. With it off
//! (the default) [`boot`] returns `None` before touching the filesystem, no
//! thread is spawned, and the hooks below are no-ops - the launcher behaves
//! exactly like a standalone install.
//!
//! With it on:
//! - [`boot`] runs before the game library loads and applies a staged
//!   deployment ([`apply`]); [`effective_categories`] then swaps in the
//!   deployment's categories.
//! - [`Remote::start`] spawns one std thread that syncs at boot, every
//!   `syncIntervalMins` and on MQTT `cmd/sync` ([`sync`]), applies what a
//!   sync staged as soon as no game is being played and reloads the library
//!   ([`crate::library`]), reports status,
//!   and uploads finished game sessions from the outbox ([`sessions`]) along
//!   with what went wrong - failed launches, crashes, launcher errors
//!   ([`incidents`]). A thread of its own sends how often the launcher's
//!   screens were used ([`usage`]): sums per hour, never who.
//! - With `remote.player.enabled`, players sign in by QR code ([`player`]):
//!   their sessions count towards their profile, they take screenshots
//!   ([`screenshots`]), mark favourites, and play on their own PS1/PS2
//!   memory-card slots in games with a `personal-save` option ([`saves`]);
//!   screenshots and cards are uploaded by [`uploads`].
//!
//! The wire contract is the station protocol (`docs/station-protocol.md` in
//! the web platform repository); user docs are `docs/configuration.md`
//! (`remote`) here and `docs/launcher-setup.md` in the web platform repository.

pub mod apply;
pub mod client;
pub mod game_api;
pub mod incidents;
pub mod logs;
pub mod metrics;
pub mod model;
pub mod outbox;
pub mod player;
pub mod repair;
pub mod saves;
pub mod screenshots;
pub mod sessions;
pub mod station_config;
pub mod sync;
pub mod uploads;
pub mod usage;

use crate::config::{CategoryConfig, LaunchOptionRef, RemoteConfig};
use crate::games::PackageReport;
use crate::library::{Deployment, LibrarySnapshot, LibraryStore};
use crate::system_updates::SystemUpdates;
use crate::util::lock_or_recover;
use client::{ApiError, StationClient};
use incidents::{GameExit, IncidentKind, IncidentRecord, Incidents};
use model::{read_json, truncate_chars, AppliedDeployment, RemotePaths, StagedDeployment};
use player::{PlayerEvent, Players};
use serde::Serialize;
use sessions::{Outbox, SessionRecord, SessionTracker, MAX_BATCH};
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use uploads::SaveVersions as _;

/// Server-side bounds of the station protocol (see the web platform's
/// `server/api/station/v1/*`). A value outside them would get the whole batch
/// rejected on every retry.
const MAX_ERROR_CHARS: usize = 2000;
/// The platform's bound on a reported package id (a folder name).
const MAX_GAME_ID_CHARS: usize = 255;
const MAX_CONTROLLERS: u32 = 64;
const MAX_DURATION_SECS: u64 = 7 * 24 * 3600;
const MAX_LAUNCH_OPTION: u32 = 1000;
/// Tries listed per session; the restarts after that aren't counted.
const MAX_TRIES: usize = 1000;

const RETRY_MIN: Duration = Duration::from_secs(30);
const RETRY_MAX: Duration = Duration::from_secs(30 * 60);
/// How often the copies of players' saves are gone through ([`Worker::tidy_saves`]).
const TIDY_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// While downloading, push progress to the platform at most this often.
const PROGRESS_STATUS_EVERY: Duration = Duration::from_secs(10);
/// The speed of a download is measured over this long.
const SPEED_WINDOW: Duration = Duration::from_secs(30);
/// While a staged deployment waits for the game being played, how often the
/// remote thread looks again.
const APPLY_RETRY: Duration = Duration::from_secs(10);

/// What [`boot`] hands to [`Remote::start`].
pub struct RemoteBoot {
    cfg: RemoteConfig,
    paths: RemotePaths,
    apply: apply::ApplyResult,
    booted_at: String,
    config: Option<station_config::ConfigSync>,
}

impl RemoteBoot {
    /// Lets the platform edit `config_path` ([`station_config`]). `loaded` is
    /// the config this process runs with.
    pub fn manage_config(&mut self, config_path: &Path, loaded: &crate::config::LauncherConfig) {
        self.config = Some(station_config::ConfigSync::new(
            config_path,
            self.paths.config_json(),
            loaded,
        ));
    }

    pub fn applied(&self) -> Option<&AppliedDeployment> {
        self.apply.applied.as_ref()
    }
}

/// Checks the parts of the config a sync can't work without.
fn validate_config(cfg: &RemoteConfig) -> Result<(), String> {
    client::api_base(&cfg.url)?;
    if cfg.token.trim().is_empty() {
        return Err("remote.token is empty".into());
    }
    Ok(())
}

/// Boot-time step, called before the game library loads. Returns `None` -
/// having read or written nothing - when remote management is disabled or
/// misconfigured. A deployment that would replace a package with a cut-off
/// game's save files in it is left to the remote thread, which starts after
/// they are recovered.
pub fn boot(cfg: &RemoteConfig, app_data_dir: &Path, games_dir: &Path) -> Option<RemoteBoot> {
    if !cfg.enabled {
        return None;
    }
    if let Err(e) = validate_config(cfg) {
        log::error!("remote: {e} - remote management disabled");
        return None;
    }
    let booted_at = model::now_iso();
    let paths = RemotePaths::new(app_data_dir, games_dir);
    let apply = apply::apply_pending(&paths);
    Some(RemoteBoot {
        cfg: cfg.clone(),
        paths,
        apply,
        booted_at,
        config: None,
    })
}

/// What `applied` decides about the library: its categories and previews.
pub fn deployment(applied: &AppliedDeployment) -> Deployment {
    Deployment {
        categories: applied
            .categories
            .iter()
            .map(|c| CategoryConfig {
                id: Some(c.id.clone()),
                label: c.label.clone(),
                games: c.games.clone(),
                launch_options: category_option_refs(c),
                launch_option_numbers: c.launch_options.clone(),
            })
            .collect(),
        previews: applied.previews.clone(),
    }
}

/// A deployed category's launch options as `config.yaml` names them: by id
/// where the platform sent ids, by number for the rest.
fn category_option_refs(
    c: &model::CategoryEntry,
) -> std::collections::BTreeMap<String, Vec<LaunchOptionRef>> {
    let mut out: std::collections::BTreeMap<String, Vec<LaunchOptionRef>> = c
        .launch_options
        .iter()
        .map(|(game, numbers)| {
            let refs = numbers.iter().copied().map(LaunchOptionRef::Number);
            (game.clone(), refs.collect())
        })
        .collect();
    for (game, ids) in &c.launch_option_ids {
        out.insert(
            game.clone(),
            ids.iter().cloned().map(LaunchOptionRef::Id).collect(),
        );
    }
    out
}

/// The deployment the library loads with: the applied one while remote
/// management is active and something was applied.
pub fn boot_deployment(boot: Option<&RemoteBoot>) -> Option<Deployment> {
    boot.and_then(RemoteBoot::applied).map(deployment)
}

/// The categories to load: the applied deployment's while remote management
/// is active and something was applied, otherwise `config.yaml`'s.
pub fn effective_categories(
    boot: Option<&RemoteBoot>,
    configured: &[CategoryConfig],
) -> Vec<CategoryConfig> {
    match boot_deployment(boot) {
        Some(d) => d.categories,
        None => configured.to_vec(),
    }
}

/// Flags the `previews` (the applied deployment's) among the loaded `games`. A
/// preview keeps nobody's progress: its personal-save options are dropped,
/// `save: own` starts from the station's files and a common save is a plain
/// preset, so nothing is ever uploaded
/// for a package the platform only knows as a draft.
pub fn mark_previews(previews: &[String], games: &mut [crate::types::Game]) {
    for game in games.iter_mut().filter(|g| previews.contains(&g.id)) {
        game.preview = true;
        game.saved_progress = false;
        game.launch_options.retain(|o| !o.personal_save);
        for option in &mut game.launch_options {
            match option.save.take() {
                Some(crate::types::SaveStart::Own) => {}
                // Keeps nothing: a fresh copy of the preset, every time.
                Some(crate::types::SaveStart::Common { folder, .. }) => {
                    option.save = Some(crate::types::SaveStart::Preset(folder));
                }
                other => option.save = other,
            }
        }
    }
}

/// Whether `game_id` is a preview package ([`mark_previews`]).
pub fn is_preview(state: &crate::AppState, game_id: &str) -> bool {
    state
        .library
        .snapshot()
        .games
        .iter()
        .any(|g| g.id == game_id && g.preview)
}

/// The installed games that keep a player's progress, and how. Previews keep
/// nobody's.
pub fn personal_games(
    games: &[crate::types::Game],
) -> std::collections::HashMap<String, saves::SaveKind> {
    games
        .iter()
        .filter(|g| !g.preview)
        .filter_map(|g| {
            if g.saves.is_some() {
                return Some((g.id.clone(), saves::SaveKind::Files));
            }
            let option = g.launch_options.iter().find(|o| o.personal_save)?;
            let emulator = crate::memory_cards::Emulator::of(&option.launcher)?;
            Some((g.id.clone(), saves::SaveKind::Cards(emulator)))
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SyncState {
    Idle,
    Syncing,
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatus {
    pub state: SyncState,
    pub error: Option<String>,
    pub last_sync_at: Option<String>,
    pub bytes_done: u64,
    pub bytes_total: u64,
    /// Only while downloading, and once it can be told.
    pub bytes_per_sec: Option<u64>,
    /// What changes, only while a sync is running.
    pub packages: Vec<sync::PackageProgress>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MqttIdentity {
    pub topic_prefix: String,
    pub machine_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameStatus {
    pub id: String,
    pub loaded: bool,
    pub managed: bool,
    pub error: Option<String>,
}

/// `POST /status` body.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusReport {
    pub launcher_version: String,
    pub booted_at: String,
    pub applied_revision: Option<String>,
    pub staged_revision: Option<String>,
    pub sync: SyncStatus,
    pub mqtt: Option<MqttIdentity>,
    pub steam_app_ids: Vec<u64>,
    pub games: Vec<GameStatus>,
    /// The running config and the platform revision on disk.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config: Option<station_config::ConfigStatus>,
    /// Pending updates of the operating system.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system_updates: Option<crate::system_updates::Report>,
    /// The launcher's own updates.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub launcher_update: Option<crate::updater::Report>,
    /// When the report was sent, by the station's clock: the platform compares
    /// it with its own to show clock drift.
    pub sent_at: Option<String>,
}

/// The per-package part of the status report.
pub fn game_statuses(
    report: &[PackageReport],
    applied: Option<&AppliedDeployment>,
) -> Vec<GameStatus> {
    report
        .iter()
        .map(|r| GameStatus {
            id: r.id.clone(),
            loaded: r.loaded,
            managed: applied.is_some_and(|a| a.is_managed(&r.id)),
            error: r
                .error
                .as_deref()
                .map(|e| truncate_chars(e, MAX_ERROR_CHARS)),
        })
        .collect()
}

/// Packages the station refused ([`model::screen_deployment`]) join the
/// report: on the installed version if there is one, else as an entry of
/// their own.
fn add_rejected(games: &mut Vec<GameStatus>, rejected: &[model::RejectedPackage]) {
    for r in rejected {
        let refused = format!("the station refused this update: {}", r.error);
        match games.iter_mut().find(|g| g.id == r.id) {
            Some(g) => {
                let error = match &g.error {
                    Some(e) => format!("{refused}; {e}"),
                    None => refused,
                };
                g.error = Some(truncate_chars(&error, MAX_ERROR_CHARS));
            }
            None => games.push(GameStatus {
                id: truncate_chars(&r.id, MAX_GAME_ID_CHARS),
                loaded: false,
                managed: false,
                error: Some(truncate_chars(&refused, MAX_ERROR_CHARS)),
            }),
        }
    }
}

/// Brings a record inside the server's bounds.
fn clamp_session(mut r: SessionRecord) -> SessionRecord {
    r.controllers_at_start = r.controllers_at_start.min(MAX_CONTROLLERS);
    r.controllers_max = r.controllers_max.min(MAX_CONTROLLERS);
    r.duration_secs = r.duration_secs.min(MAX_DURATION_SECS);
    r.launch_option = r.launch_option.clamp(1, MAX_LAUNCH_OPTION);
    r.tries.truncate(MAX_TRIES);
    for secs in &mut r.tries {
        *secs = (*secs).min(MAX_DURATION_SECS);
    }
    r
}

enum Command {
    Sync,
    /// Upload the outboxes (sessions, incidents).
    Flush,
    /// The library was reloaded: report the packages again.
    Library,
    /// Something in the status report changed.
    Status,
}

/// Runs the closure it is given, holding launches off, unless a game is
/// being played (or its save is still being put away). Returns whether it ran.
pub type PackagesIdle = Box<dyn Fn(&mut dyn FnMut()) -> bool + Send>;

/// Handle kept in `AppState` while remote management is active.
pub struct Remote {
    tx: Mutex<Sender<Command>>,
    tracker: Arc<SessionTracker>,
    outbox: Arc<Outbox>,
    incidents: Arc<Incidents>,
    /// `Some` with `remote.player.enabled`.
    players: Option<Arc<Players>>,
    /// Without players: the store of save files (presets, new games, common
    /// saves), with its own upload queue. `None` when the client can't be built.
    saves: Option<Arc<saves::Saves>>,
    /// Sends the log files (`cmd/upload_logs`); `None` when it can't be built.
    logs_client: Option<StationClient>,
    /// An upload of the log files is under way.
    logs_busy: Arc<std::sync::atomic::AtomicBool>,
    /// What the frontend counted ([`usage`]).
    usage: Arc<usage::UsageStore>,
}

/// What the player features need from the launcher at start.
pub struct PlayerHooks {
    /// Installed games that keep a player's progress.
    pub personal_games: std::collections::HashMap<String, saves::SaveKind>,
    pub memory_cards: Arc<crate::memory_cards::MemoryCards>,
    /// Delivers `player_changed` to the frontend.
    pub emit: Box<dyn Fn(&PlayerEvent) + Send + Sync>,
}

/// The save store of a station without player sign-in: common saves still
/// sync with the platform, through an upload queue of its own.
fn start_saves(
    boot: &RemoteBoot,
    memory_cards: Arc<crate::memory_cards::MemoryCards>,
) -> Option<Arc<saves::Saves>> {
    let client = match StationClient::new(&boot.cfg) {
        Ok(c) => c,
        Err(e) => {
            log::error!("remote: {e} - common saves stay on this station for this run");
            return None;
        }
    };
    let uploads = uploads::Uploads::new(&boot.paths);
    let saves = saves::Saves::new(
        boot.paths.clone(),
        false,
        Arc::clone(&uploads),
        memory_cards,
        std::collections::HashMap::new(),
    );
    uploads.set_versions(saves.clone());
    saves.set_client(client.clone());
    saves.recover();
    uploads.start(client);
    Some(saves)
}

fn start_players(boot: &RemoteBoot, hooks: PlayerHooks) -> Option<Arc<Players>> {
    if !boot.cfg.players_enabled() {
        return None;
    }
    let client = match StationClient::new(&boot.cfg) {
        Ok(c) => c,
        Err(e) => {
            log::error!("remote: {e} - player sign-in disabled for this run");
            return None;
        }
    };
    let players = Players::new(
        boot.cfg.player.clone(),
        boot.paths.clone(),
        client,
        hooks.memory_cards,
        hooks.personal_games,
        hooks.emit,
    );
    players.start();
    log::info!("remote: player sign-in enabled");
    Some(players)
}

impl Remote {
    /// Spawns the remote management thread (and the player threads).
    /// `packages_idle` guards applying a deployment while the launcher runs.
    pub fn start(
        boot: RemoteBoot,
        mqtt: Option<MqttIdentity>,
        library: Arc<LibraryStore>,
        player_hooks: PlayerHooks,
        running_game: metrics::RunningGameFn,
        packages_idle: PackagesIdle,
        system_updates: Arc<SystemUpdates>,
        launcher_updates: Arc<crate::updater::LauncherUpdates>,
    ) -> Arc<Remote> {
        let (tx, rx) = mpsc::channel();
        let applied_revision = boot.applied().map(|a| a.revision.clone());
        let outbox = Arc::new(Outbox::new(boot.paths.outbox()));
        let incident_outbox = Arc::new(incidents::Outbox::new(boot.paths.incidents_outbox()));
        let wake = Mutex::new(tx.clone());
        let incidents = Arc::new(Incidents::new(
            Arc::clone(&incident_outbox),
            applied_revision.clone(),
            Box::new(move || {
                let _ = lock_or_recover(&wake).send(Command::Flush);
            }),
        ));
        incidents::install(&incidents);
        let memory_cards = Arc::clone(&player_hooks.memory_cards);
        let players = start_players(&boot, player_hooks);
        let saves = match players {
            Some(_) => None,
            None => start_saves(&boot, memory_cards),
        };
        let worker_players = players.clone();
        let worker_saves = players
            .as_ref()
            .map(|p| Arc::clone(p.saves()))
            .or_else(|| saves.clone());
        let tracker = Arc::new(SessionTracker::new(applied_revision.clone()));
        let usage = Arc::new(usage::UsageStore::load(boot.paths.usage_json()));
        // Without a client the counters only fill up to their limit.
        if let Ok(client) = StationClient::new(&boot.cfg) {
            usage::start(Arc::clone(&usage), client);
        }
        let remote = Arc::new(Remote {
            tx: Mutex::new(tx),
            tracker: Arc::clone(&tracker),
            outbox: Arc::clone(&outbox),
            incidents: Arc::clone(&incidents),
            players,
            saves,
            logs_client: StationClient::new(&boot.cfg).ok(),
            logs_busy: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            usage,
        });

        let interval = match boot.cfg.sync_interval_mins {
            0 => None,
            m => Some(Duration::from_secs(u64::from(m) * 60)),
        };
        let initial_error = boot.apply.error.clone();
        let base = StatusReport {
            launcher_version: env!("CARGO_PKG_VERSION").to_string(),
            booted_at: boot.booted_at.clone(),
            applied_revision,
            staged_revision: None,
            sync: SyncStatus {
                state: if initial_error.is_some() {
                    SyncState::Error
                } else {
                    SyncState::Idle
                },
                error: initial_error.map(|e| truncate_chars(&e, MAX_ERROR_CHARS)),
                last_sync_at: None,
                bytes_done: 0,
                bytes_total: 0,
                bytes_per_sec: None,
                packages: vec![],
            },
            mqtt,
            steam_app_ids: Vec::new(),
            games: game_statuses(&library.snapshot().report, boot.applied()),
            config: None,
            system_updates: None,
            launcher_update: None,
            sent_at: None,
        };
        let wake = Mutex::new(lock_or_recover(&remote.tx).clone());
        system_updates.on_change(move || {
            let _ = lock_or_recover(&wake).send(Command::Status);
        });
        let wake = Mutex::new(lock_or_recover(&remote.tx).clone());
        launcher_updates.on_change(move || {
            let _ = lock_or_recover(&wake).send(Command::Status);
        });

        let spawned = std::thread::Builder::new()
            .name("remote".into())
            .spawn(move || {
                let client = match StationClient::new(&boot.cfg) {
                    Ok(c) => c,
                    Err(e) => {
                        log::error!("remote: {e} - remote sync disabled for this run");
                        return;
                    }
                };
                log::info!(
                    "remote: management enabled (sync every {})",
                    interval
                        .map(|d| format!("{} min", d.as_secs() / 60))
                        .unwrap_or_else(|| "boot / cmd/sync only".into())
                );
                let appdata = boot.paths.dir.parent().map(Path::to_path_buf);
                metrics::start(
                    client.clone(),
                    boot.cfg.metrics_interval_secs,
                    [
                        Some(("games", boot.paths.games.clone())),
                        appdata.map(|d| ("launcher data", d)),
                        Some(("system", PathBuf::from("/"))),
                    ]
                    .into_iter()
                    .flatten()
                    .collect(),
                    running_game,
                );
                Worker {
                    client,
                    paths: boot.paths,
                    applied: boot.apply.applied,
                    interval,
                    report: base,
                    outbox,
                    incident_outbox,
                    status_failing: false,
                    players: worker_players,
                    saves: worker_saves,
                    config: boot.config,
                    library,
                    tracker,
                    incidents,
                    packages_idle,
                    apply_waiting: false,
                    system_updates: Some(system_updates),
                    launcher_updates: Some(launcher_updates),
                }
                .run(rx);
            });
        if let Err(e) = spawned {
            log::error!("remote: cannot spawn the remote thread: {e}");
        }
        remote
    }

    fn send(&self, cmd: Command) -> bool {
        lock_or_recover(&self.tx).send(cmd).is_ok()
    }

    /// Queues a sync. `false` when the remote thread isn't running.
    pub fn request_sync(&self) -> bool {
        self.send(Command::Sync)
    }

    /// Sends the launcher's log files to the platform in the background
    /// (`cmd/upload_logs`). Returns how many there are, or why it can't.
    pub fn upload_logs(&self, request_id: Option<String>) -> Result<usize, &'static str> {
        let client = self
            .logs_client
            .clone()
            .ok_or("remote client unavailable")?;
        let files = crate::logging::log_files();
        if files.is_empty() {
            return Err("no log files");
        }
        if self.logs_busy.swap(true, Ordering::SeqCst) {
            return Err("already sending the logs");
        }
        let count = files.len().min(logs::MAX_FILES);
        let busy = Arc::clone(&self.logs_busy);
        let spawned = std::thread::Builder::new()
            .name("remote-logs".into())
            .spawn(move || {
                match logs::upload(&client, files, request_id) {
                    Ok(n) => log::info!("remote: sent {n} log file(s)"),
                    Err(e) => log::warn!("remote: sending the log files failed: {e}"),
                }
                busy.store(false, Ordering::SeqCst);
            });
        if spawned.is_err() {
            self.logs_busy.store(false, Ordering::SeqCst);
            return Err("cannot start the upload");
        }
        Ok(count)
    }

    /// The usage counters ([`usage`]).
    pub fn usage(&self) -> &Arc<usage::UsageStore> {
        &self.usage
    }

    /// The library was reloaded ([`LibraryStore::on_change`]).
    pub fn library_changed(&self, library: &LibrarySnapshot) {
        if let Some(players) = &self.players {
            players
                .saves()
                .set_personal_games(personal_games(&library.games));
        }
        self.send(Command::Library);
    }

    pub fn players(&self) -> Option<&Arc<Players>> {
        self.players.as_ref()
    }

    /// The store of save files: the players', or the station's own. `None`
    /// when neither could be started.
    pub fn saves(&self) -> Option<&Arc<saves::Saves>> {
        self.players
            .as_ref()
            .map(|p| p.saves())
            .or(self.saves.as_ref())
    }

    pub fn session_started(&self, game_id: &str, option: Option<usize>, controllers: usize) {
        let session_id = self.players.as_ref().and_then(|p| p.session_id());
        self.tracker.begin(game_id, option, controllers, session_id);
    }

    pub fn observe_controllers(&self, count: usize) {
        self.tracker.observe_controllers(count);
    }

    /// Called from the game watcher's exit path: one local fsynced append,
    /// then a wake-up for the uploader. Never blocks on the network.
    /// `restarting`: the player's saves are put away as usual, but the session
    /// goes on once the game is back. `true` when the signed-in player's save
    /// has something new in it.
    pub fn session_ended(&self, game_id: &str, duration_secs: u64, restarting: bool) -> bool {
        let saved = self
            .players
            .as_ref()
            .is_some_and(|players| players.session_ended(game_id));
        if restarting {
            self.tracker.carry_over(game_id, duration_secs);
        } else {
            self.record_session(game_id, duration_secs);
        }
        saved
    }

    /// Queues the session of `game_id`, `duration_secs` after its last start.
    fn record_session(&self, game_id: &str, duration_secs: u64) {
        let Some(record) = self
            .tracker
            .finish(game_id, duration_secs, chrono::Utc::now())
        else {
            return;
        };
        if let Err(e) = self.outbox.append(&record) {
            log::warn!("remote: cannot record session of '{game_id}': {e}");
            return;
        }
        self.send(Command::Flush);
    }

    /// A launch the launcher couldn't carry out. `option` is 0-based.
    pub fn launch_failed(&self, game_id: &str, option: Option<usize>, error: &str) {
        self.incidents.report(
            IncidentKind::LaunchFailed,
            error,
            incidents::Details {
                game_id: Some(game_id.to_string()),
                launch_option: Some(clamp_launch_option(option)),
                ..incidents::Details::default()
            },
        );
    }

    /// Called from the game watcher's exit path, before [`Self::session_ended`]:
    /// records the exit when it looks like a failure ([`incidents::classify_exit`]).
    /// `output` is only asked for in that case.
    pub fn game_exited(
        &self,
        game_id: &str,
        exit: &GameExit,
        output: impl FnOnce() -> Vec<String>,
    ) {
        let Some((kind, message)) = incidents::classify_exit(exit) else {
            return;
        };
        self.incidents.report(
            kind,
            &message,
            incidents::Details {
                game_id: Some(game_id.to_string()),
                launch_option: self.tracker.launch_option_of(game_id),
                exit_code: exit.exit_code,
                signal: exit.signal.map(incidents::signal_name),
                duration_secs: Some(exit.duration_secs.min(MAX_DURATION_SECS)),
                output: output(),
                ..incidents::Details::default()
            },
        );
    }
}

fn clamp_launch_option(option: Option<usize>) -> u32 {
    u32::try_from(option.unwrap_or(0).saturating_add(1))
        .unwrap_or(MAX_LAUNCH_OPTION)
        .clamp(1, MAX_LAUNCH_OPTION)
}

/// Exponential retry delay: 30 s, 1 min, 2 min, … capped at 30 min.
fn backoff(failures: u32) -> Duration {
    let factor = 1u32 << failures.saturating_sub(1).min(6);
    (RETRY_MIN * factor).min(RETRY_MAX)
}

struct Worker {
    client: StationClient,
    paths: RemotePaths,
    applied: Option<AppliedDeployment>,
    interval: Option<Duration>,
    report: StatusReport,
    outbox: Arc<Outbox>,
    incident_outbox: Arc<incidents::Outbox>,
    status_failing: bool,
    /// Told when sessions reached the platform: the signed-in player's
    /// stats changed.
    players: Option<Arc<Players>>,
    saves: Option<Arc<saves::Saves>>,
    config: Option<station_config::ConfigSync>,
    library: Arc<LibraryStore>,
    tracker: Arc<SessionTracker>,
    incidents: Arc<Incidents>,
    packages_idle: PackagesIdle,
    /// A staged deployment waits for the game being played to end.
    apply_waiting: bool,
    system_updates: Option<Arc<SystemUpdates>>,
    launcher_updates: Option<Arc<crate::updater::LauncherUpdates>>,
}

impl Worker {
    fn run(mut self, rx: mpsc::Receiver<Command>) {
        self.post_status();
        let mut sync_failures: u32 = 0;
        let mut flush_failures: u32 = 0;
        let mut tidy_failures: u32 = 0;

        let mut next_sync = self.after_sync(&mut sync_failures, Instant::now());
        let mut next_flush = self.after_flush(&mut flush_failures, Instant::now());
        let mut next_tidy = self.tidy_saves(&mut tidy_failures, Instant::now());

        loop {
            let now = Instant::now();
            let next_apply = self.apply_waiting.then_some(now + APPLY_RETRY);
            let wake = [next_sync, next_flush, next_apply]
                .into_iter()
                .flatten()
                .fold(next_tidy, Instant::min);
            let cmd = match rx.recv_timeout(wake.saturating_duration_since(now)) {
                Ok(cmd) => Some(cmd),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            let mut want_sync = false;
            let mut want_flush = false;
            let mut library_changed = false;
            let mut status_changed = false;
            for c in cmd
                .into_iter()
                .chain(std::iter::from_fn(|| rx.try_recv().ok()))
            {
                match c {
                    Command::Sync => want_sync = true,
                    Command::Flush => want_flush = true,
                    Command::Library => library_changed = true,
                    Command::Status => status_changed = true,
                }
            }
            if self.apply_waiting && !want_sync && self.apply_staged() {
                self.post_status();
            }
            if library_changed {
                self.report_library();
            }
            // A sync posts the status anyway.
            if status_changed && !want_sync {
                self.post_status();
            }
            let now = Instant::now();
            if want_sync || next_sync.is_some_and(|t| t <= now) {
                next_sync = self.after_sync(&mut sync_failures, now);
                // A sync is also a good moment to retry the outbox.
                want_flush = true;
            }
            // A new session doesn't jump an active backoff.
            let flush_due = next_flush.is_none_or(|t| t <= now);
            if (want_flush && flush_due) || next_flush.is_some_and(|t| t <= now) {
                next_flush = self.after_flush(&mut flush_failures, now);
            }
            if next_tidy <= now {
                next_tidy = self.tidy_saves(&mut tidy_failures, now);
            }
        }
    }

    /// Deletes the copies of players' saves that nobody used for a month, and
    /// those of players whose data was deleted on the platform. Also on a
    /// station nobody signs in to any more. Returns when to do it again.
    fn tidy_saves(&self, failures: &mut u32, now: Instant) -> Instant {
        let Some(saves) = &self.saves else {
            return now + TIDY_EVERY;
        };
        saves.sweep();
        match saves.forget_deleted_players() {
            Ok(done) => {
                *failures = 0;
                now + if done { TIDY_EVERY } else { RETRY_MAX }
            }
            Err(e) => {
                *failures += 1;
                if *failures == 1 {
                    log::warn!("remote: cannot ask which players' data was deleted: {e}");
                }
                now + backoff(*failures)
            }
        }
    }

    /// Runs a sync; returns when the next one is due.
    fn after_sync(&mut self, failures: &mut u32, now: Instant) -> Option<Instant> {
        if self.sync_once() {
            *failures = 0;
            self.interval.map(|d| now + d)
        } else {
            *failures += 1;
            let retry = backoff(*failures);
            Some(now + self.interval.map_or(retry, |d| d.min(retry)))
        }
    }

    /// Flushes the outboxes; returns when to retry (`None` = nothing pending).
    fn after_flush(&mut self, failures: &mut u32, now: Instant) -> Option<Instant> {
        // Both are tried: a stuck session upload doesn't hold incidents back.
        let sessions = self.flush_sessions();
        let incidents = self.flush_incidents();
        match sessions.and(incidents) {
            Ok(()) => {
                *failures = 0;
                None
            }
            Err(e) => {
                *failures += 1;
                let retry = backoff(*failures);
                if *failures == 1 || failures.is_power_of_two() {
                    log::warn!(
                        "remote: upload failed ({e}); {} session(s) and {} incident(s) pending, \
                         retrying in {}s",
                        self.outbox.len(),
                        self.incident_outbox.len(),
                        retry.as_secs()
                    );
                }
                Some(now + retry)
            }
        }
    }

    fn status_report(&self) -> StatusReport {
        let mut r = self.report.clone();
        let staged = read_json::<StagedDeployment>(&self.paths.staged_json())
            .ok()
            .flatten();
        let rejected = match &staged {
            Some(s) => s.deployment.rejected.clone(),
            None => self
                .applied
                .as_ref()
                .map(|a| a.rejected.clone())
                .unwrap_or_default(),
        };
        add_rejected(&mut r.games, &rejected);
        r.staged_revision = staged.map(|s| s.deployment.revision);
        r.steam_app_ids = crate::steam::installed_app_ids();
        r.config = self.config.as_ref().map(|c| {
            let mut status = c.status().clone();
            status.error = status.error.map(|e| truncate_chars(&e, MAX_ERROR_CHARS));
            status
        });
        r.system_updates = self.system_updates.as_ref().map(|u| u.report());
        r.launcher_update = self.launcher_updates.as_ref().map(|u| u.report());
        r.sent_at = Some(model::now_iso());
        r
    }

    fn post_status(&mut self) {
        let report = self.status_report();
        post_status_logged(&self.client, &report, &mut self.status_failing);
    }

    /// One sync attempt followed by a status report. Returns success.
    fn sync_once(&mut self) -> bool {
        // An interrupted apply has to finish before anything new is staged.
        if self.paths.journal_json().exists() {
            self.apply_staged();
        }
        self.report.sync.state = SyncState::Syncing;
        self.report.sync.bytes_done = 0;
        self.report.sync.bytes_total = 0;
        self.post_status();

        let started = Instant::now();
        let mut last_post: Option<Instant> = None;
        let mut speed = Speed::default();
        let mut progress_report = self.status_report();
        let client = &self.client;
        let status_failing = &mut self.status_failing;
        let result = sync::sync(
            client,
            &self.paths,
            self.applied.as_ref(),
            &mut |progress| {
                let now = Instant::now();
                speed.add(now, progress.received);
                let sync = &mut progress_report.sync;
                sync.bytes_done = progress.bytes_done;
                sync.bytes_total = progress.bytes_total;
                // The first one right away: it says what there is to load.
                if last_post.is_none_or(|at| now.duration_since(at) >= PROGRESS_STATUS_EVERY) {
                    last_post = Some(now);
                    sync.bytes_per_sec = speed.bytes_per_sec(now, progress.received);
                    sync.packages.clone_from(&progress.packages);
                    post_status_logged(client, &progress_report, status_failing);
                }
            },
        );
        self.report.sync.bytes_done = progress_report.sync.bytes_done;
        self.report.sync.bytes_total = progress_report.sync.bytes_total;
        self.report.sync.last_sync_at = Some(model::now_iso());

        let ok = match result {
            Ok(outcome) => {
                match &outcome {
                    sync::SyncOutcome::Staged {
                        revision,
                        packages,
                        downloaded_bytes,
                    } => log::info!(
                        "remote: revision {revision} staged ({packages} package(s), \
                         {downloaded_bytes} bytes downloaded in {}s)",
                        started.elapsed().as_secs()
                    ),
                    sync::SyncOutcome::UpToDate => log::info!("remote: deployment is up to date"),
                    sync::SyncOutcome::Unchanged => log::debug!("remote: deployment unchanged"),
                }
                self.report.sync.state = SyncState::Idle;
                self.report.sync.error = None;
                true
            }
            Err(e) => {
                log::warn!("remote: sync failed: {e}");
                self.report.sync.state = SyncState::Error;
                self.report.sync.error = Some(truncate_chars(&e, MAX_ERROR_CHARS));
                false
            }
        };
        self.apply_staged();
        self.sync_config();
        self.post_status();
        ok
    }

    /// Applies a staged deployment (or finishes an interrupted apply) and
    /// reloads the library - unless a game is being played (or left save files
    /// in a package), in which case [`Self::run`] tries again every
    /// [`APPLY_RETRY`]. Returns whether anything was applied or failed (the
    /// status report changed).
    fn apply_staged(&mut self) -> bool {
        if !self.paths.staged_json().exists() && !self.paths.journal_json().exists() {
            self.apply_waiting = false;
            return false;
        }
        let mut result = None;
        let (library, paths) = (Arc::clone(&self.library), &self.paths);
        (self.packages_idle)(&mut || {
            let hold = library.hold();
            let applied = apply::apply_pending(paths);
            if applied.waiting {
                return;
            }
            library.set_deployment(applied.applied.as_ref().map(deployment));
            drop(hold);
            // Before a launch that waits for this looks its game up.
            library.reload();
            result = Some(applied);
        });
        let Some(result) = result else {
            if !self.apply_waiting {
                log::info!(
                    "remote: a staged deployment waits for the game being played to end, or for \
                     its save files to be put away"
                );
            }
            self.apply_waiting = true;
            return false;
        };
        self.apply_waiting = false;
        if let Some(e) = &result.error {
            self.report.sync.state = SyncState::Error;
            self.report.sync.error = Some(truncate_chars(e, MAX_ERROR_CHARS));
        }
        let revision = result.applied.as_ref().map(|a| a.revision.clone());
        self.tracker.set_revision(revision.clone());
        self.incidents.set_revision(revision.clone());
        self.report.applied_revision = revision;
        self.applied = result.applied;
        self.report.games = game_statuses(&self.library.snapshot().report, self.applied.as_ref());
        true
    }

    /// The library was reloaded: report its packages if they changed.
    fn report_library(&mut self) {
        let games = game_statuses(&self.library.snapshot().report, self.applied.as_ref());
        if games != self.report.games {
            self.report.games = games;
            self.post_status();
        }
    }

    /// Fetches the config the platform keeps for this station and writes it
    /// when it is new. Its own failures don't fail the sync: the packages are
    /// staged either way.
    fn sync_config(&mut self) {
        let Some(config) = self.config.as_mut() else {
            return;
        };
        match self.client.station_config() {
            Ok(managed) => {
                let live = config.offer(managed.as_ref());
                if let (Some(live), Some(updates)) = (live, &self.system_updates) {
                    updates.set_config(live);
                }
            }
            Err(e) => log::warn!("remote: cannot fetch the station config: {e}"),
        }
    }

    /// Uploads the outbox in batches until it is empty or a request fails.
    fn flush_sessions(&mut self) -> Result<(), String> {
        let mut uploaded = false;
        loop {
            let batch = self
                .outbox
                .pending(MAX_BATCH)
                .map_err(|e| format!("cannot read the outbox: {e}"))?;
            if batch.is_empty() {
                // The account panel shows the game just played without
                // waiting for the next heartbeat.
                if let (true, Some(players)) = (uploaded, &self.players) {
                    players.refresh();
                }
                return Ok(());
            }
            uploaded = true;
            let batch: Vec<SessionRecord> = batch.into_iter().map(clamp_session).collect();
            match self.client.post_sessions(&batch) {
                Ok(_) => self.ack(&batch)?,
                // The server rejected the batch's shape: find the record(s)
                // it chokes on so one bad entry can't block the outbox forever.
                Err(ApiError::Status(400 | 422, _)) => self.upload_one_by_one(&batch)?,
                Err(e) => return Err(e.to_string()),
            }
        }
    }

    fn upload_one_by_one(&mut self, batch: &[SessionRecord]) -> Result<(), String> {
        for record in batch {
            match self.client.post_sessions(std::slice::from_ref(record)) {
                Ok(_) => {}
                Err(ApiError::Status(code @ (400 | 422), msg)) => {
                    log::warn!(
                        "remote: server rejected session {} of '{}' (HTTP {code}: {msg}) - dropped",
                        record.id,
                        record.game_id
                    );
                }
                Err(e) => return Err(e.to_string()),
            }
            self.ack(std::slice::from_ref(record))?;
        }
        Ok(())
    }

    /// Uploads the incident outbox. A batch the server refuses is retried
    /// record by record, dropping the ones it rejects.
    fn flush_incidents(&mut self) -> Result<(), String> {
        loop {
            let batch = self
                .incident_outbox
                .pending(incidents::MAX_BATCH)
                .map_err(|e| format!("cannot read the incident outbox: {e}"))?;
            if batch.is_empty() {
                return Ok(());
            }
            match self.client.post_incidents(&batch) {
                Ok(()) => self.ack_incidents(&batch)?,
                Err(ApiError::Status(400 | 422, _)) => {
                    for record in &batch {
                        match self.client.post_incidents(std::slice::from_ref(record)) {
                            Ok(()) => {}
                            Err(ApiError::Status(code @ (400 | 422), msg)) => log::warn!(
                                "remote: server rejected incident {} (HTTP {code}: {msg}) - dropped",
                                record.id
                            ),
                            Err(e) => return Err(e.to_string()),
                        }
                        self.ack_incidents(std::slice::from_ref(record))?;
                    }
                }
                Err(e) => return Err(e.to_string()),
            }
        }
    }

    fn ack_incidents(&self, records: &[IncidentRecord]) -> Result<(), String> {
        let ids: HashSet<String> = records.iter().map(|r| r.id.clone()).collect();
        self.incident_outbox
            .ack(&ids)
            .map_err(|e| format!("cannot update the incident outbox: {e}"))
    }

    fn ack(&self, records: &[SessionRecord]) -> Result<(), String> {
        let ids: HashSet<String> = records.iter().map(|r| r.id.clone()).collect();
        self.outbox
            .ack(&ids)
            .map_err(|e| format!("cannot update the outbox: {e}"))
    }
}

/// How fast a download has been going lately.
#[derive(Default)]
struct Speed {
    /// What had arrived at a time, oldest first.
    samples: VecDeque<(Instant, u64)>,
}

impl Speed {
    fn add(&mut self, now: Instant, received: u64) {
        let since = |at: Instant| now.duration_since(at);
        if self
            .samples
            .back()
            .is_some_and(|(at, _)| since(*at) < Duration::from_secs(1))
        {
            return;
        }
        self.samples.push_back((now, received));
        while self
            .samples
            .get(1)
            .is_some_and(|(at, _)| since(*at) >= SPEED_WINDOW)
        {
            self.samples.pop_front();
        }
    }

    /// None in the first seconds, when it would only be a guess.
    fn bytes_per_sec(&self, now: Instant, received: u64) -> Option<u64> {
        let (at, before) = self.samples.front()?;
        let secs = now.duration_since(*at).as_secs();
        (secs >= 5).then(|| received.saturating_sub(*before) / secs)
    }
}

fn post_status_logged(client: &StationClient, report: &StatusReport, failing: &mut bool) {
    match client.post_status(report) {
        Ok(()) => {
            if *failing {
                log::info!("remote: status reporting recovered");
            }
            *failing = false;
        }
        Err(e) => {
            if !*failing {
                log::warn!("remote: status report failed: {e}");
            }
            *failing = true;
        }
    }
}

// ── Hooks called from the rest of the launcher ──────────────────────────────
//
// All of them are no-ops unless remote management is active, so the
// standalone code paths are unchanged.

fn with_remote(app: &tauri::AppHandle, f: impl FnOnce(&crate::AppState, &Remote)) {
    use tauri::Manager;
    if let Some(state) = app.try_state::<crate::AppState>() {
        if let Some(remote) = state.remote.as_deref() {
            f(&state, remote);
        }
    }
}

/// The `SIDEQUEST_*` environment a launch of `game_id` with `launch` (0-based
/// `option`) starts with: a game API token from the platform when player
/// sign-in is on. Blocks up to a few seconds - call it off the UI thread.
/// Steam games get nothing: Steam starts them, not the launcher.
pub fn launch_env(
    app: &tauri::AppHandle,
    game_id: &str,
    option: Option<usize>,
    launch: &crate::types::LaunchOption,
) -> Vec<(String, String)> {
    if matches!(launch.launcher, crate::types::Launcher::Steam { .. }) {
        return Vec::new();
    }
    let option = option.unwrap_or(0);
    let token = players(app).and_then(|p| p.game_token(game_id, option));
    game_api::game_env(
        game_id,
        option,
        launch.leaderboard.as_deref(),
        token.as_ref(),
    )
}

/// A launch of `game_id` with the 0-based launch option `option` succeeded.
pub fn on_launch(app: &tauri::AppHandle, game_id: &str, option: Option<usize>) {
    with_remote(app, |state, remote| {
        // An admin trying a draft: no statistics should count it.
        if is_preview(state, game_id) {
            return;
        }
        remote.session_started(
            game_id,
            option,
            state.controller_count.load(Ordering::Relaxed),
        )
    });
}

/// `game_id` stopped after `elapsed_secs` (the playtime clock), for good or to
/// be started again (`restarting`: still the same session). `true` when the
/// signed-in player's save has something new in it.
pub fn on_session_end(
    app: &tauri::AppHandle,
    game_id: &str,
    elapsed_secs: u64,
    restarting: bool,
) -> bool {
    let mut saved = false;
    with_remote(app, |_, remote| {
        saved = remote.session_ended(game_id, elapsed_secs, restarting);
    });
    saved
}

/// The game `game_id` was closed to be started again, and didn't: its session
/// ended with the last try.
pub fn on_restart_failed(app: &tauri::AppHandle, game_id: &str) {
    with_remote(app, |_, remote| remote.record_session(game_id, 0));
}

/// A launch of `game_id` failed. Not an incident when a game was simply
/// running already, or when the launch was called off.
pub fn on_launch_failed(
    app: &tauri::AppHandle,
    game_id: &str,
    option: Option<usize>,
    error: &crate::types::LauncherError,
) {
    use crate::types::LauncherError::{AlreadyRunning, Cancelled};
    if matches!(error, AlreadyRunning | Cancelled) {
        return;
    }
    with_remote(app, |_, remote| {
        remote.launch_failed(game_id, option, &error.to_string())
    });
}

/// The game `game_id` stopped; call before [`on_session_end`].
pub fn on_game_exit(
    app: &tauri::AppHandle,
    game_id: &str,
    exit: &GameExit,
    output: impl FnOnce() -> Vec<String>,
) {
    with_remote(app, |_, remote| remote.game_exited(game_id, exit, output));
}

pub fn on_controller_count(app: &tauri::AppHandle, count: usize) {
    with_remote(app, |_, remote| remote.observe_controllers(count));
}

/// The usage counters, with remote management on.
pub fn usage(app: &tauri::AppHandle) -> Option<Arc<usage::UsageStore>> {
    let mut out = None;
    with_remote(app, |_, remote| out = Some(Arc::clone(remote.usage())));
    out
}

/// The player features, when enabled.
pub fn players(app: &tauri::AppHandle) -> Option<Arc<Players>> {
    let mut out = None;
    with_remote(app, |_, remote| out = remote.players().cloned());
    out
}

/// The screenshot button (controller Share, Print key) while a game is
/// running: a signed-in player gets the screenshot on their profile, anyone
/// else is told to sign in. Either way a toast over the game says so. Does
/// nothing with player sign-in off.
pub fn request_screenshot(app: &tauri::AppHandle) {
    use player::ScreenshotOutcome;
    with_remote(app, |state, remote| {
        let Some(players) = remote.players() else {
            log::info!("remote: screenshot ignored - player sign-in is off");
            return;
        };
        if !state.game_process.is_running() {
            log::info!("remote: screenshot ignored - no game is running");
            return;
        }
        let Some(game) = state.game_process.current_game_id_snapshot() else {
            return;
        };
        let pulse = Arc::clone(&state.feedback_pulse);
        let language = state.ui_config.language.clone();
        players.screenshot(
            &game,
            Box::new(move |outcome| {
                use crate::toast::{Message, Toast};
                let (message, image) = match outcome {
                    ScreenshotOutcome::Saved(preview) => {
                        pulse.store(true, Ordering::Relaxed);
                        (Message::ScreenshotSaved, preview)
                    }
                    ScreenshotOutcome::SignInNeeded => (Message::ScreenshotSignIn, None),
                    ScreenshotOutcome::Failed => (Message::ScreenshotFailed, None),
                };
                let (title, body) = crate::toast::text(message, &language);
                crate::toast::show(&Toast::new(title, body).with_image(image));
            }),
        );
    });
}

/// The ack of `cmd/upload_logs`: `None` when remote management is off.
pub(crate) fn upload_logs_result(started: Option<Result<usize, &str>>) -> (bool, String) {
    match started {
        None => (false, "remote disabled".into()),
        Some(Ok(n)) => (true, format!("sending {n} log file(s)")),
        Some(Err(e)) => (false, e.into()),
    }
}

/// `cmd/sync` over MQTT. `request` is `None` when remote management is off;
/// otherwise it queues a sync and reports whether the remote thread took it.
pub(crate) fn run_sync_action(
    request: Option<&dyn Fn() -> bool>,
    publish_result: &dyn Fn(bool, &str),
) {
    match request {
        None => publish_result(false, "remote disabled"),
        Some(request) if request() => publish_result(true, "sync requested"),
        Some(_) => publish_result(false, "remote sync unavailable"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    fn idle_worker(
        paths: RemotePaths,
        library: Arc<LibraryStore>,
        idle: Arc<AtomicBool>,
    ) -> Worker {
        let outbox = Arc::new(Outbox::new(paths.outbox()));
        let incident_outbox = Arc::new(incidents::Outbox::new(paths.incidents_outbox()));
        Worker {
            client: StationClient::new(&enabled_cfg()).unwrap(),
            applied: None,
            interval: None,
            report: StatusReport {
                launcher_version: "test".into(),
                booted_at: model::now_iso(),
                applied_revision: None,
                staged_revision: None,
                sync: SyncStatus {
                    state: SyncState::Idle,
                    error: None,
                    last_sync_at: None,
                    bytes_done: 0,
                    bytes_total: 0,
                    bytes_per_sec: None,
                    packages: vec![],
                },
                mqtt: None,
                steam_app_ids: vec![],
                games: game_statuses(&library.snapshot().report, None),
                config: None,
                system_updates: None,
                launcher_update: None,
                sent_at: None,
            },
            outbox,
            incidents: Arc::new(Incidents::new(
                Arc::clone(&incident_outbox),
                None,
                Box::new(|| {}),
            )),
            incident_outbox,
            status_failing: false,
            players: None,
            saves: None,
            config: None,
            tracker: Arc::new(SessionTracker::new(None)),
            packages_idle: Box::new(move |change| {
                let idle = idle.load(Ordering::SeqCst);
                if idle {
                    change();
                }
                idle
            }),
            apply_waiting: false,
            system_updates: None,
            launcher_updates: None,
            library,
            paths,
        }
    }

    #[test]
    fn a_staged_deployment_is_applied_and_loaded_once_no_game_is_played() {
        use sync::tests::{paths, FakeSource};
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        let manifest: &[u8] = b"title: Celeste\ndeveloper: D\nplayers: 1\nreleaseDate: 2018\n\
            launchers:\n  - type: steam\n    appId: 504230\n";
        let mut src = FakeSource::new("r1", &[("celeste", &[("manifest.yaml", manifest, 0o644)])]);
        src.dep.categories.push(model::CategoryEntry {
            id: "party".into(),
            label: "Party".into(),
            games: vec!["celeste".into()],
            launch_options: Default::default(),
            launch_option_ids: Default::default(),
        });
        sync::sync(&src, &p, None, &mut |_| {}).unwrap();

        let library = LibraryStore::load(&p.games, vec![], None);
        let idle = Arc::new(AtomicBool::new(false));
        let mut worker = idle_worker(p.clone(), Arc::clone(&library), Arc::clone(&idle));

        assert!(!worker.apply_staged(), "a game is being played");
        assert!(worker.apply_waiting);
        assert!(library.snapshot().games.is_empty());
        assert!(p.staged_json().exists());

        idle.store(true, Ordering::SeqCst);
        assert!(worker.apply_staged());
        assert!(!worker.apply_waiting);
        assert_eq!(worker.report.applied_revision.as_deref(), Some("r1"));
        let now = library.snapshot();
        assert_eq!(now.games[0].id, "celeste");
        assert_eq!(now.categories[0].id, "party");
        assert!(worker.report.games[0].managed);

        assert!(!worker.apply_staged(), "nothing left to apply");
    }

    // Such a launch goes on, by the library, as soon as the packages are free.
    #[test]
    fn a_launch_that_waited_for_an_update_finds_it_in_the_library() {
        use sync::tests::{paths, FakeSource};
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        let manifest: &[u8] = b"title: Celeste\ndeveloper: D\nplayers: 1\nreleaseDate: 2018\n\
            launchers:\n  - type: steam\n    appId: 504230\n";
        let src = FakeSource::new("r1", &[("celeste", &[("manifest.yaml", manifest, 0o644)])]);
        sync::sync(&src, &p, None, &mut |_| {}).unwrap();

        let library = LibraryStore::load(&p.games, vec![], None);
        let mut worker = idle_worker(p, Arc::clone(&library), Arc::default());
        let games = Arc::new(Mutex::new(None));
        let then = Arc::clone(&games);
        worker.packages_idle = Box::new(move |change| {
            change();
            *then.lock().unwrap() = Some(library.snapshot().games.len());
            true
        });
        assert!(worker.apply_staged());
        assert_eq!(*games.lock().unwrap(), Some(1));
    }

    #[test]
    fn a_staged_deployment_waits_for_save_files_still_in_a_package() {
        use sync::tests::{paths, FakeSource};
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        let src = FakeSource::new("r1", &[("neon", &[("manifest.yaml", b"n1", 0o644)])]);
        sync::sync(&src, &p, None, &mut |_| {}).unwrap();
        let root = p.games.canonicalize().unwrap().join("neon/Saves");
        let record = serde_json::json!({
            "playerId": "", "sessionId": "", "game": "neon", "slot": 1,
            "emulator": "files", "baseline": {},
            "files": {
                "root": root, "rules": ["*.sav"],
                "offLimits": { "folders": [], "package": "", "files": [] },
                "phase": "mounted",
            },
        });
        model::write_json_atomic(&p.mounted_save(), &record).unwrap();
        let library = LibraryStore::load(&p.games, vec![], None);
        let idle = Arc::new(AtomicBool::new(true));
        let mut worker = idle_worker(p.clone(), library, idle);

        assert!(!worker.apply_staged());
        assert!(worker.apply_waiting, "it looks again");
        assert!(!p.live_pkg("neon").exists());

        std::fs::remove_file(p.mounted_save()).unwrap();
        assert!(worker.apply_staged());
        assert_eq!(worker.report.applied_revision.as_deref(), Some("r1"));
    }

    #[test]
    fn the_players_saves_are_gone_through_daily_and_sooner_when_that_failed() {
        let dir = tempfile::TempDir::new().unwrap();
        let paths = RemotePaths::new(&dir.path().join("appdata"), &dir.path().join("games"));
        let library = LibraryStore::load(&paths.games, vec![], None);
        let mut worker = idle_worker(paths.clone(), library, Arc::default());
        let now = Instant::now();
        let mut failures = 0;
        assert_eq!(worker.tidy_saves(&mut failures, now), now + TIDY_EVERY);

        let saves = saves::Saves::new(
            paths.clone(),
            false,
            uploads::Uploads::new(&paths),
            crate::memory_cards::MemoryCards::new(&paths.dir, &Default::default()),
            Default::default(),
        );
        let cfg = RemoteConfig {
            url: "http://127.0.0.1:1".into(),
            ..enabled_cfg()
        };
        saves.set_client(StationClient::new(&cfg).unwrap());
        worker.saves = Some(saves);
        assert_eq!(
            worker.tidy_saves(&mut failures, now),
            now + TIDY_EVERY,
            "nobody to ask about"
        );

        let player = paths.players_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(player.join("saves/ico/1")).unwrap();
        std::fs::write(player.join("saves/ico/1/Mcd001.ps2"), "card").unwrap();
        let state = r#"{"games":{"ico":{"1":{"version":1,"files":{}}}}}"#;
        std::fs::write(player.join("saves.json"), state).unwrap();
        assert_eq!(worker.tidy_saves(&mut failures, now), now + RETRY_MIN);
        assert_eq!(worker.tidy_saves(&mut failures, now), now + RETRY_MIN * 2);
        assert!(player.join("saves/ico/1/Mcd001.ps2").exists());
    }

    fn enabled_cfg() -> RemoteConfig {
        RemoteConfig {
            enabled: true,
            url: "https://launcher.example.com".into(),
            token: "sls_test".into(),
            ..RemoteConfig::default()
        }
    }

    fn tree(dir: &Path) -> Vec<String> {
        fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                out.push(p.strip_prefix(base).unwrap().to_string_lossy().into_owned());
                if p.is_dir() {
                    walk(base, &p, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(dir, dir, &mut out);
        out.sort();
        out
    }

    // REMOTE-06: the disabled path touches nothing - not even a staged
    // deployment left over from when it was enabled.
    #[test]
    fn disabled_boot_reads_and_writes_nothing() {
        let dir = tempfile::TempDir::new().unwrap();
        let appdata = dir.path().join("appdata");
        let games = appdata.join("games");
        std::fs::create_dir_all(games.join("celeste")).unwrap();
        std::fs::write(games.join("celeste/manifest.yaml"), "x").unwrap();
        let staged = appdata.join("remote/staged.json");
        std::fs::create_dir_all(staged.parent().unwrap()).unwrap();
        std::fs::write(&staged, "{not even valid json").unwrap();
        let before = tree(dir.path());

        for cfg in [
            RemoteConfig::default(),
            RemoteConfig {
                enabled: false,
                ..enabled_cfg()
            },
        ] {
            assert!(boot(&cfg, &appdata, &games).is_none());
        }
        assert_eq!(tree(dir.path()), before);
        assert_eq!(
            std::fs::read_to_string(&staged).unwrap(),
            "{not even valid json"
        );

        // A fresh install: no remote dir appears at all.
        let fresh = tempfile::TempDir::new().unwrap();
        assert!(boot(
            &RemoteConfig::default(),
            fresh.path(),
            &fresh.path().join("games")
        )
        .is_none());
        assert!(tree(fresh.path()).is_empty());
    }

    #[test]
    fn misconfigured_remote_is_treated_as_disabled() {
        let dir = tempfile::TempDir::new().unwrap();
        for cfg in [
            RemoteConfig {
                token: " ".into(),
                ..enabled_cfg()
            },
            RemoteConfig {
                url: "not a url".into(),
                ..enabled_cfg()
            },
        ] {
            assert!(boot(&cfg, dir.path(), &dir.path().join("games")).is_none());
        }
        assert!(tree(dir.path()).is_empty());
    }

    #[test]
    fn categories_come_from_config_unless_a_deployment_is_applied() {
        let configured = vec![CategoryConfig {
            id: None,
            label: "Local".into(),
            games: vec!["a".into()],
            launch_options: Default::default(),
            launch_option_numbers: Default::default(),
        }];
        assert_eq!(effective_categories(None, &configured).len(), 1);

        let dir = tempfile::TempDir::new().unwrap();
        let games = dir.path().join("games");
        let b = boot(&enabled_cfg(), dir.path(), &games).unwrap();
        assert!(b.applied().is_none());
        assert_eq!(
            effective_categories(Some(&b), &configured)[0].label,
            "Local"
        );

        let applied = AppliedDeployment {
            revision: "r1".into(),
            generated_at: None,
            applied_at: model::now_iso(),
            categories: vec![model::CategoryEntry {
                id: "party".into(),
                label: "Party".into(),
                games: vec!["celeste".into()],
                launch_options: Default::default(),
                launch_option_ids: Default::default(),
            }],
            games: vec![],
            rejected: vec![],
            previews: vec![],
        };
        model::write_json_atomic(
            &RemotePaths::new(dir.path(), &games).applied_json(),
            &applied,
        )
        .unwrap();
        let b = boot(&enabled_cfg(), dir.path(), &games).unwrap();
        let cats = effective_categories(Some(&b), &configured);
        assert_eq!(cats.len(), 1);
        assert_eq!(cats[0].id.as_deref(), Some("party"));
        assert_eq!(cats[0].games, vec!["celeste"]);
    }

    #[test]
    fn previews_of_the_applied_deployment_are_marked_and_keep_no_progress() {
        use crate::types::{sample_game, Launcher, SaveStart};
        let dir = tempfile::TempDir::new().unwrap();
        let games_dir = dir.path().join("games");
        let applied = AppliedDeployment {
            revision: "r1".into(),
            generated_at: None,
            applied_at: model::now_iso(),
            categories: vec![],
            games: vec![],
            rejected: vec![],
            previews: vec!["ico.preview".into()],
        };
        model::write_json_atomic(
            &RemotePaths::new(dir.path(), &games_dir).applied_json(),
            &applied,
        )
        .unwrap();
        let b = boot(&enabled_cfg(), dir.path(), &games_dir).unwrap();

        let exe = || Launcher::Executable {
            path: "/bin/true".into(),
            args: vec![],
            working_dir: None,
        };
        let mut preview = sample_game("ico.preview", vec![exe(), exe(), exe()]);
        preview.saved_progress = true;
        preview.launch_options[0].save = Some(SaveStart::Own);
        preview.launch_options[1].personal_save = true;
        preview.launch_options[2].save = Some(SaveStart::Common {
            folder: "/games/ico.preview/presets/all".into(),
            key: "presets/all".into(),
        });
        let mut games = vec![sample_game("ico", vec![exe()]), preview];

        mark_previews(&[], &mut games);
        assert!(!games[1].preview);
        mark_previews(&boot_deployment(Some(&b)).unwrap().previews, &mut games);
        assert!(!games[0].preview);
        let p = &games[1];
        assert!(p.preview && !p.saved_progress);
        assert_eq!(p.launch_options.len(), 2);
        assert_eq!(p.launch_options[0].save, None);
        assert_eq!(
            p.launch_options[1].save,
            Some(SaveStart::Preset("/games/ico.preview/presets/all".into()))
        );
    }

    #[test]
    fn upload_logs_acks_by_remote_state() {
        assert_eq!(upload_logs_result(None), (false, "remote disabled".into()));
        assert_eq!(
            upload_logs_result(Some(Ok(3))),
            (true, "sending 3 log file(s)".into())
        );
        assert_eq!(
            upload_logs_result(Some(Err("already sending the logs"))),
            (false, "already sending the logs".into())
        );
    }

    // REMOTE-07: cmd/sync verb table.
    #[test]
    fn sync_action_acks_by_remote_state() {
        let acks = std::sync::Mutex::new(Vec::<(bool, String)>::new());
        let publish = |ok: bool, m: &str| acks.lock().unwrap().push((ok, m.to_string()));

        run_sync_action(None, &publish);
        let queued = std::cell::Cell::new(0);
        let request = || {
            queued.set(queued.get() + 1);
            true
        };
        run_sync_action(Some(&request), &publish);
        run_sync_action(Some(&|| false), &publish);

        assert_eq!(queued.get(), 1);
        assert_eq!(
            *acks.lock().unwrap(),
            vec![
                (false, "remote disabled".to_string()),
                (true, "sync requested".to_string()),
                (false, "remote sync unavailable".to_string()),
            ]
        );
    }

    #[test]
    fn status_report_matches_the_protocol_shape() {
        let report = StatusReport {
            launcher_version: "1.0.0".into(),
            booted_at: "2026-10-23T18:02:11.000Z".into(),
            applied_revision: None,
            staged_revision: Some("r2".into()),
            sync: SyncStatus {
                state: SyncState::Idle,
                error: None,
                last_sync_at: None,
                bytes_done: 0,
                bytes_total: 0,
                bytes_per_sec: Some(2_500_000),
                packages: vec![sync::PackageProgress {
                    id: "celeste".into(),
                    bytes_done: 10,
                    bytes_total: 40,
                }],
            },
            mqtt: Some(MqttIdentity {
                topic_prefix: "gamestation".into(),
                machine_id: "cab-01".into(),
            }),
            steam_app_ids: vec![504230],
            games: game_statuses(
                &[PackageReport {
                    id: "local".into(),
                    loaded: false,
                    error: Some("x".repeat(5000)),
                    warnings: vec![],
                }],
                None,
            ),
            config: Some(station_config::ConfigStatus {
                running: serde_json::json!({ "ui": { "language": "en" } }),
                revision: Some("c2".into()),
                running_revision: None,
                error: None,
            }),
            system_updates: None,
            launcher_update: None,
            sent_at: Some("2026-10-23T18:05:00.000Z".into()),
        };
        let v = serde_json::to_value(&report).unwrap();
        assert_eq!(v["config"]["running"]["ui"]["language"], "en");
        assert_eq!(v["config"]["revision"], "c2");
        assert!(v["config"]["runningRevision"].is_null());
        assert!(v["config"]["error"].is_null());
        assert_eq!(v["sync"]["state"], "idle");
        assert_eq!(v["mqtt"]["machineId"], "cab-01");
        assert_eq!(v["stagedRevision"], "r2");
        assert!(v["appliedRevision"].is_null());
        assert_eq!(v["steamAppIds"][0], 504230);
        assert_eq!(v["games"][0]["managed"], false);
        assert_eq!(
            v["games"][0]["error"].as_str().unwrap().chars().count(),
            MAX_ERROR_CHARS
        );
        for key in ["launcherVersion", "bootedAt", "sync", "games", "sentAt"] {
            assert!(v.get(key).is_some(), "{key}");
        }
        assert!(v["sync"].get("lastSyncAt").is_some());
        assert!(v["sync"].get("bytesTotal").is_some());
        assert_eq!(v["sync"]["bytesPerSec"], 2_500_000);
        assert_eq!(v["sync"]["packages"][0]["id"], "celeste");
        assert_eq!(v["sync"]["packages"][0]["bytesDone"], 10);
        assert_eq!(v["sync"]["packages"][0]["bytesTotal"], 40);
    }

    #[test]
    fn sessions_are_clamped_into_server_bounds() {
        let r = clamp_session(SessionRecord {
            id: "x".into(),
            game_id: "g".into(),
            launch_option: 5000,
            started_at: String::new(),
            ended_at: String::new(),
            duration_secs: u64::MAX,
            controllers_at_start: 100,
            controllers_max: 200,
            revision: None,
            session_id: None,
            tries: vec![u64::MAX; MAX_TRIES + 1],
        });
        assert_eq!(r.tries, vec![MAX_DURATION_SECS; MAX_TRIES]);
        assert_eq!(r.launch_option, MAX_LAUNCH_OPTION);
        assert_eq!(r.duration_secs, MAX_DURATION_SECS);
        assert_eq!(r.controllers_at_start, MAX_CONTROLLERS);
        assert_eq!(r.controllers_max, MAX_CONTROLLERS);
    }

    #[test]
    fn the_speed_of_a_download_is_that_of_the_last_half_minute() {
        const MB: u64 = 1_000_000;
        let start = Instant::now();
        let at = |secs: u64| start + Duration::from_secs(secs);
        let mut speed = Speed::default();
        assert_eq!(speed.bytes_per_sec(at(0), 0), None);
        speed.add(at(0), 0);
        assert_eq!(
            speed.bytes_per_sec(at(2), 8 * MB),
            None,
            "too early to tell"
        );
        // A minute at 4 MB/s, then the line gets slower.
        for s in 1..=60 {
            speed.add(at(s), s * 4 * MB);
        }
        assert_eq!(speed.bytes_per_sec(at(60), 240 * MB), Some(4 * MB));
        for s in 1..=40 {
            speed.add(at(60 + s), (240 + s) * MB);
        }
        assert_eq!(speed.bytes_per_sec(at(100), 280 * MB), Some(MB));
        assert!(speed.samples.len() <= 32);
        // Nothing arrives any more.
        assert_eq!(speed.bytes_per_sec(at(170), 280 * MB), Some(300_000));
    }

    #[test]
    fn backoff_grows_and_caps() {
        assert_eq!(backoff(1), Duration::from_secs(30));
        assert_eq!(backoff(2), Duration::from_secs(60));
        assert_eq!(backoff(3), Duration::from_secs(120));
        assert_eq!(backoff(50), RETRY_MAX);
    }
}
