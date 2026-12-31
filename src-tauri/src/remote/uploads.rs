// SPDX-License-Identifier: GPL-3.0-or-later
//! Screenshots, memory cards, common saves and what players did in the
//! launcher itself, on their way to the platform.
//!
//! A job is queued in `<appdata>/remote/uploads.jsonl` together with a
//! content-addressed copy of every file it references
//! (`<appdata>/remote/upload-blobs/<sha256>`), so what gets uploaded is
//! exactly what existed when the job was queued, whatever happens to the
//! original afterwards. The `remote-uploads` thread sends the files
//! (`HEAD`/`PUT /uploads/{sha256}`) and then the record (`POST /screenshots`,
//! `PUT /saves/{slug}`, `PUT /common-saves/{slug}`, `POST /player-events`),
//! oldest job first. A job leaves the queue when the platform accepted it, or
//! when it can never be accepted (unknown player session; for a screenshot or
//! an event also a rejected shape, or a platform too old to know events);
//! network and server errors are retried with backoff, so uploads survive
//! outages and reboots.
//! A save the platform refuses (`400`/`404`/`413`/`415`/`422` - a reverse
//! proxy's body limit, a blob collected before the record arrived, …) is a
//! player's progress: it stays queued and is retried on its own backoff,
//! without holding up the rest of the queue. Later saves of the same slot
//! wait for it, so an older save never lands on top of a newer one. A common
//! save (nobody's, [`super::saves`]) is dropped on `400` / `404` as the
//! protocol says, and otherwise waits and retries like a player's. The
//! station's copy of a dropped save stays: it was never confirmed
//! ([`SaveVersions::uploaded`]), so the next launch on it queues it again.

use super::client::{ApiError, StationClient, MAX_UPLOAD_BYTES};
use super::model::{fsync_dir, is_valid_sha256, remove_file_durable, sha256_file, RemotePaths};
use super::outbox::{JsonlOutbox, OutboxRecord};
use crate::util::lock_or_recover;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveFile {
    pub name: String,
    pub sha256: String,
    pub size: u64,
}

/// `POST /screenshots` body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenshotUpload {
    pub id: String,
    pub session_id: String,
    pub game_id: String,
    pub taken_at: String,
    pub sha256: String,
    pub size: u64,
}

/// `PUT /saves/{slug}` body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveUpload {
    pub id: String,
    pub session_id: String,
    pub slot: u8,
    pub emulator: String,
    pub base_version: Option<u64>,
    pub saved_at: String,
    pub files: Vec<SaveFile>,
    /// Only for the slot's history, never the player's current save: cards
    /// the station couldn't tell apart from the platform's (saves.rs).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub archive: bool,
}

/// `PUT /common-saves/{slug}` body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommonSaveUpload {
    pub id: String,
    /// The preset folder, normalised ([`crate::games::preset_key`]).
    pub preset: String,
    /// The version the station started from; 0 = the package's preset.
    pub base_version: u64,
    pub saved_at: String,
    pub files: Vec<SaveFile>,
}

/// What a player can do in the launcher itself that the platform wants to
/// know (it may give a medal for it).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlayerEventKind {
    /// Entered the code that opens the easter egg.
    EasterEgg,
}

/// `POST /player-events` body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerEventUpload {
    pub session_id: String,
    pub kind: PlayerEventKind,
    pub at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum UploadJob {
    Screenshot {
        shot: ScreenshotUpload,
    },
    #[serde(rename_all = "camelCase")]
    Save {
        player_id: String,
        game: String,
        save: SaveUpload,
    },
    CommonSave {
        game: String,
        save: CommonSaveUpload,
    },
    PlayerEvent {
        id: String,
        event: PlayerEventUpload,
    },
}

impl OutboxRecord for UploadJob {
    fn record_id(&self) -> &str {
        match self {
            UploadJob::Screenshot { shot } => &shot.id,
            UploadJob::Save { save, .. } => &save.id,
            UploadJob::CommonSave { save, .. } => &save.id,
            UploadJob::PlayerEvent { id, .. } => id,
        }
    }
}

impl UploadJob {
    fn blobs(&self) -> Vec<&str> {
        match self {
            UploadJob::Screenshot { shot } => vec![shot.sha256.as_str()],
            UploadJob::Save { save, .. } => save.files.iter().map(|f| f.sha256.as_str()).collect(),
            UploadJob::CommonSave { save, .. } => {
                save.files.iter().map(|f| f.sha256.as_str()).collect()
            }
            UploadJob::PlayerEvent { .. } => vec![],
        }
    }
}

/// What the uploader needs from the memory-card side.
pub trait SaveVersions: Send + Sync {
    /// The save version the station's copy of the slot is based on, as far
    /// as it knows; `None` = no local record (use the job's own base).
    fn current_version(&self, player_id: &str, game: &str, slot: u8) -> Option<Option<u64>>;
    /// The platform has `save`: as the new `version`, or (`archive`) in the
    /// history below it. Nothing else counts as uploaded.
    fn uploaded(&self, player_id: &str, game: &str, version: u64, save: &SaveUpload);
    /// Deletes the copies of saves nobody used for a month. Called when the
    /// queue drained a job, which may have held one back.
    fn sweep(&self);
    /// The version the station's copy of a common save is based on, as far
    /// as it knows (`None`: use the job's own base).
    fn common_version(&self, _game: &str, _preset: &str) -> Option<u64> {
        None
    }
    /// The platform stored `save` as the new `version` of a common save.
    fn common_uploaded(&self, _game: &str, _version: u64, _save: &CommonSaveUpload) {}
}

/// Screenshots wait in the queue up to these bounds (a station offline for
/// weeks, or a platform that refuses them); past them a new one is refused.
/// Memory cards are always queued: they are a player's progress.
const MAX_QUEUED_SCREENSHOTS: usize = 500;
const MAX_QUEUED_SCREENSHOT_BYTES: u64 = 2 * 1024 * 1024 * 1024;

const RETRY_MIN: Duration = Duration::from_secs(30);
const RETRY_MAX: Duration = Duration::from_secs(30 * 60);
const BATCH: usize = 32;

fn backoff(failures: u32) -> Duration {
    let factor = 1u32 << failures.saturating_sub(1).min(6);
    (RETRY_MIN * factor).min(RETRY_MAX)
}

pub struct Uploads {
    outbox: JsonlOutbox<UploadJob>,
    blobs: PathBuf,
    /// Held while a blob is written and its job appended, and while unused
    /// blobs are collected - so a blob is never collected before its job is
    /// in the queue.
    blob_lock: Mutex<()>,
    tx: Mutex<Option<Sender<()>>>,
    versions: OnceLock<Arc<dyn SaveVersions>>,
    /// Told when a player's save left the queue.
    on_save_sent: OnceLock<Box<dyn Fn() + Send + Sync>>,
    /// Saves the platform refused, by job id: when to try each one again.
    deferred: Mutex<HashMap<String, Deferred>>,
}

struct Deferred {
    failures: u32,
    at: Instant,
}

enum Failure {
    /// Never acceptable - drop the job.
    Drop(String),
    /// The platform refused this job: a save is tried again later on its
    /// own, a screenshot or an event is dropped.
    Rejected(String),
    /// Platform unreachable or failing - retry the whole queue later.
    Retry(String),
}

fn classify(e: ApiError) -> Failure {
    match e {
        ApiError::PlayerSessionUnknown => Failure::Drop(e.to_string()),
        ApiError::Status(400 | 404 | 413 | 415 | 422, _) => Failure::Rejected(e.to_string()),
        e => Failure::Retry(e.to_string()),
    }
}

/// The save a job is a version of: its later versions wait for it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum SaveKey {
    /// Player, game, slot.
    Player(String, String, u8),
    /// Game, preset.
    Common(String, String),
}

fn slot_key(job: &UploadJob) -> Option<SaveKey> {
    match job {
        UploadJob::Save {
            player_id,
            game,
            save,
        } => Some(SaveKey::Player(player_id.clone(), game.clone(), save.slot)),
        UploadJob::CommonSave { game, save } => {
            Some(SaveKey::Common(game.clone(), save.preset.clone()))
        }
        UploadJob::Screenshot { .. } | UploadJob::PlayerEvent { .. } => None,
    }
}

/// A common save the platform can never take (`400`: invalid, or a file the
/// station didn't upload; `404`: a game it doesn't know) is dropped.
fn classify_common(e: ApiError) -> Failure {
    match e {
        ApiError::Status(400 | 404, _) => Failure::Drop(e.to_string()),
        e => classify(e),
    }
}

/// The jobs to send now, oldest first: all but the saves waiting for their
/// next attempt, and the later saves of the same slot.
fn due_jobs(
    jobs: Vec<UploadJob>,
    deferred: &HashMap<String, Deferred>,
    now: Instant,
) -> Vec<UploadJob> {
    let mut waiting = HashSet::new();
    jobs.into_iter()
        .filter(|job| {
            let Some(key) = slot_key(job) else {
                return true;
            };
            if waiting.contains(&key) {
                return false;
            }
            if deferred.get(job.record_id()).is_some_and(|d| d.at > now) {
                waiting.insert(key);
                return false;
            }
            true
        })
        .collect()
}

impl Uploads {
    pub fn new(paths: &RemotePaths) -> Arc<Self> {
        Arc::new(Self {
            outbox: JsonlOutbox::new(paths.uploads_outbox()),
            blobs: paths.upload_blobs_dir(),
            blob_lock: Mutex::new(()),
            tx: Mutex::new(None),
            versions: OnceLock::new(),
            on_save_sent: OnceLock::new(),
            deferred: Mutex::new(HashMap::new()),
        })
    }

    pub fn set_versions(&self, versions: Arc<dyn SaveVersions>) {
        let _ = self.versions.set(versions);
    }

    /// `f` runs on the upload thread after a player's save left the queue:
    /// from then on the platform's answer is the newest state again.
    pub fn on_save_sent(&self, f: Box<dyn Fn() + Send + Sync>) {
        let _ = self.on_save_sent.set(f);
    }

    fn blob_path(&self, sha256: &str) -> PathBuf {
        self.blobs.join(sha256)
    }

    /// Copies (or, with `take`, moves) `src` into the blob store.
    fn store_blob(&self, src: &Path, sha256: &str, take: bool) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.blobs)?;
        let target = self.blob_path(sha256);
        if target.exists() {
            if take {
                std::fs::remove_file(src)?;
            }
            return Ok(());
        }
        if take {
            std::fs::File::open(src)?.sync_all()?;
            std::fs::rename(src, &target)
        } else {
            let tmp = self.blobs.join(format!(".{sha256}.tmp"));
            std::fs::copy(src, &tmp)?;
            std::fs::File::open(&tmp)?.sync_all()?;
            std::fs::rename(&tmp, &target)
        }
    }

    /// Queues a job. Its files are on the disk before the line that names them.
    fn append(&self, job: &UploadJob) -> std::io::Result<()> {
        fsync_dir(&self.blobs);
        self.outbox.append(job)
    }

    fn wake(&self) {
        if let Some(tx) = lock_or_recover(&self.tx).as_ref() {
            let _ = tx.send(());
        }
    }

    /// Queues a captured screenshot; the file is moved into the blob store.
    pub fn enqueue_screenshot(
        &self,
        file: &Path,
        session_id: &str,
        game_id: &str,
        taken_at: String,
    ) -> Result<(), String> {
        let size = std::fs::metadata(file)
            .map_err(|e| format!("{}: {e}", file.display()))?
            .len();
        if size == 0 || size > MAX_UPLOAD_BYTES {
            let _ = std::fs::remove_file(file);
            return Err(format!("screenshot has an unusable size ({size} bytes)"));
        }
        let (count, bytes) = self.queued_screenshots();
        if count >= MAX_QUEUED_SCREENSHOTS || bytes + size > MAX_QUEUED_SCREENSHOT_BYTES {
            let _ = std::fs::remove_file(file);
            return Err(format!(
                "the upload queue is full ({count} screenshots, {} MiB) - not kept",
                bytes / (1024 * 1024)
            ));
        }
        let sha256 = sha256_file(file).map_err(|e| format!("{}: {e}", file.display()))?;
        let job = UploadJob::Screenshot {
            shot: ScreenshotUpload {
                id: uuid::Uuid::new_v4().to_string(),
                session_id: session_id.to_string(),
                game_id: game_id.to_string(),
                taken_at,
                sha256: sha256.clone(),
                size,
            },
        };
        {
            let _guard = lock_or_recover(&self.blob_lock);
            self.store_blob(file, &sha256, true)
                .map_err(|e| format!("cannot keep the screenshot: {e}"))?;
            self.append(&job)
                .map_err(|e| format!("cannot queue the screenshot: {e}"))?;
        }
        self.wake();
        Ok(())
    }

    /// Queues a new version of a player's memory cards; `files` are
    /// (path on disk, wire entry), copied into the blob store and listed as
    /// the save's files.
    pub fn enqueue_save(
        &self,
        player_id: &str,
        game: &str,
        mut save: SaveUpload,
        files: &[(PathBuf, SaveFile)],
    ) -> Result<(), String> {
        save.files = files.iter().map(|(_, f)| f.clone()).collect();
        {
            let _guard = lock_or_recover(&self.blob_lock);
            for (path, f) in files {
                self.store_blob(path, &f.sha256, false)
                    .map_err(|e| format!("cannot keep {}: {e}", path.display()))?;
            }
            self.append(&UploadJob::Save {
                player_id: player_id.to_string(),
                game: game.to_string(),
                save,
            })
            .map_err(|e| format!("cannot queue the save: {e}"))?;
        }
        self.wake();
        Ok(())
    }

    /// Queues a new version of a common save; `files` as for
    /// [`Self::enqueue_save`].
    pub fn enqueue_common_save(
        &self,
        game: &str,
        mut save: CommonSaveUpload,
        files: &[(PathBuf, SaveFile)],
    ) -> Result<(), String> {
        save.files = files.iter().map(|(_, f)| f.clone()).collect();
        {
            let _guard = lock_or_recover(&self.blob_lock);
            for (path, f) in files {
                self.store_blob(path, &f.sha256, false)
                    .map_err(|e| format!("cannot keep {}: {e}", path.display()))?;
            }
            self.append(&UploadJob::CommonSave {
                game: game.to_string(),
                save,
            })
            .map_err(|e| format!("cannot queue the common save: {e}"))?;
        }
        self.wake();
        Ok(())
    }

    /// Queues something the player of `session_id` did in the launcher.
    /// Once per session is enough while it waits.
    pub fn enqueue_event(
        &self,
        session_id: &str,
        kind: PlayerEventKind,
        at: String,
    ) -> Result<(), String> {
        let _guard = lock_or_recover(&self.blob_lock);
        let waiting = self.jobs().unwrap_or_default().iter().any(|j| {
            matches!(j, UploadJob::PlayerEvent { event, .. }
                if event.session_id == session_id && event.kind == kind)
        });
        if !waiting {
            self.outbox
                .append(&UploadJob::PlayerEvent {
                    id: uuid::Uuid::new_v4().to_string(),
                    event: PlayerEventUpload {
                        session_id: session_id.to_string(),
                        kind,
                        at,
                    },
                })
                .map_err(|e| format!("cannot queue a player's event: {e}"))?;
        }
        self.wake();
        Ok(())
    }

    /// Drops the queued saves of `players`, whose data was deleted. Their
    /// other jobs name a session the platform doesn't know any more: it
    /// refuses them for good.
    pub fn forget_players(&self, players: &HashSet<String>) {
        let theirs: HashSet<String> = self
            .jobs()
            .unwrap_or_default()
            .iter()
            .filter(
                |j| matches!(j, UploadJob::Save { player_id, .. } if players.contains(player_id)),
            )
            .map(|j| j.record_id().to_string())
            .collect();
        if theirs.is_empty() {
            return;
        }
        if let Err(e) = self.outbox.ack(&theirs) {
            log::warn!("remote: cannot update the upload queue: {e}");
        }
        self.collect_blobs();
    }

    /// The queued jobs; `None` when the queue can't be read - then nothing
    /// may be assumed uploaded.
    fn jobs(&self) -> Option<Vec<UploadJob>> {
        self.outbox
            .pending(usize::MAX)
            .map_err(|e| log::warn!("remote: cannot read the upload queue: {e}"))
            .ok()
    }

    /// Number and total size of the queued screenshots.
    fn queued_screenshots(&self) -> (usize, u64) {
        self.jobs()
            .unwrap_or_default()
            .iter()
            .filter_map(|j| match j {
                UploadJob::Screenshot { shot } => Some(shot.size),
                UploadJob::Save { .. }
                | UploadJob::CommonSave { .. }
                | UploadJob::PlayerEvent { .. } => None,
            })
            .fold((0, 0), |(n, total), size| (n + 1, total + size))
    }

    /// Whether a save of the slot is still waiting to upload - the
    /// station's copy is then newer than the platform's. Also when the
    /// queue can't be read: then a sync mustn't download over the slot.
    /// History-only uploads (`archive`) don't count: their cards are kept in
    /// the queue's own copies.
    pub fn has_pending_save(&self, player_id: &str, game: &str, slot: u8) -> bool {
        self.jobs().is_none_or(|jobs| {
            jobs.iter().any(|j| {
                matches!(j, UploadJob::Save { player_id: p, game: g, save } if p == player_id && g == game && save.slot == slot && !save.archive)
            })
        })
    }

    /// Whether a version of the common save of `game`'s `preset` is still
    /// waiting to upload - the station's copy is then the newest one. Also
    /// when the queue can't be read.
    pub fn has_pending_common_save(&self, game: &str, preset: &str) -> bool {
        self.jobs().is_none_or(|jobs| {
            jobs.iter().any(|j| {
                matches!(j, UploadJob::CommonSave { game: g, save } if g == game && save.preset == preset)
            })
        })
    }

    /// The games of which a save of the player is still waiting to upload.
    /// None of them when the queue can't be read.
    pub fn games_with_pending_save(&self, player_id: &str) -> HashSet<String> {
        self.jobs()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|j| match j {
                UploadJob::Save {
                    player_id: p,
                    game,
                    save,
                } if p == player_id && !save.archive => Some(game),
                _ => None,
            })
            .collect()
    }

    /// Players that still have saves in the queue; `None` when the queue
    /// can't be read (keep every player's cards then).
    pub fn pending_players(&self) -> Option<HashSet<String>> {
        Some(
            self.jobs()?
                .into_iter()
                .filter_map(|j| match j {
                    UploadJob::Save { player_id, .. } => Some(player_id),
                    UploadJob::Screenshot { .. }
                    | UploadJob::CommonSave { .. }
                    | UploadJob::PlayerEvent { .. } => None,
                })
                .collect(),
        )
    }

    pub fn len(&self) -> usize {
        self.outbox.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Removes blobs no queued job references any more.
    fn collect_blobs(&self) {
        let _guard = lock_or_recover(&self.blob_lock);
        // An unreadable queue may still reference every blob.
        let Some(jobs) = self.jobs() else {
            return;
        };
        let referenced: HashSet<String> = jobs
            .iter()
            .flat_map(|j| j.blobs().into_iter().map(String::from))
            .collect();
        let Ok(entries) = std::fs::read_dir(&self.blobs) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !referenced.contains(&name) {
                let _ = remove_file_durable(&entry.path());
            }
        }
    }

    /// Spawns the `remote-uploads` thread.
    pub fn start(self: &Arc<Self>, client: StationClient) {
        let (tx, rx) = mpsc::channel();
        *lock_or_recover(&self.tx) = Some(tx);
        let me = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("remote-uploads".into())
            .spawn(move || me.run(&client, rx));
        if let Err(e) = spawned {
            log::error!("remote: cannot spawn the upload thread: {e}");
        }
    }

    fn run(&self, client: &StationClient, rx: mpsc::Receiver<()>) {
        self.collect_blobs();
        let mut failures = 0u32;
        let mut retry_at: Option<Instant> = Some(Instant::now());
        loop {
            let wait = retry_at.map_or(Duration::from_secs(3600), |t| {
                t.saturating_duration_since(Instant::now())
            });
            match rx.recv_timeout(wait) {
                Ok(()) => {
                    while rx.try_recv().is_ok() {}
                    // A new job doesn't jump an active backoff.
                    if failures > 0 && retry_at.is_some_and(|t| t > Instant::now()) {
                        continue;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            match self.flush(client) {
                Ok(next_deferred) => {
                    failures = 0;
                    retry_at = next_deferred;
                }
                Err(e) => {
                    failures += 1;
                    let delay = backoff(failures);
                    if failures == 1 || failures.is_power_of_two() {
                        log::warn!(
                            "remote: upload failed ({e}); {} pending, retrying in {}s",
                            self.len(),
                            delay.as_secs()
                        );
                    }
                    retry_at = Some(Instant::now() + delay);
                }
            }
        }
    }

    /// Sends every job that is due; `Ok` carries when the next refused save
    /// is due again, if any.
    fn flush(&self, client: &StationClient) -> Result<Option<Instant>, String> {
        loop {
            let jobs = self
                .outbox
                .pending(usize::MAX)
                .map_err(|e| format!("cannot read the upload queue: {e}"))?;
            let due = {
                let mut deferred = lock_or_recover(&self.deferred);
                deferred.retain(|id, _| jobs.iter().any(|j| j.record_id() == id));
                due_jobs(jobs, &deferred, Instant::now())
            };
            if due.is_empty() {
                return Ok(lock_or_recover(&self.deferred).values().map(|d| d.at).min());
            }
            // Slots with a save refused in this pass: their later saves wait.
            let mut refused = HashSet::new();
            for job in due.into_iter().take(BATCH) {
                let key = slot_key(&job);
                if key.as_ref().is_some_and(|k| refused.contains(k)) {
                    continue;
                }
                match self.send(client, &job) {
                    Ok(()) => {}
                    Err(Failure::Rejected(msg)) if key.is_some() => {
                        self.defer(job.record_id(), &msg);
                        refused.extend(key);
                        continue;
                    }
                    Err(Failure::Drop(msg) | Failure::Rejected(msg)) => {
                        log::warn!(
                            "remote: platform rejected upload {} ({msg}) - dropped",
                            job.record_id()
                        );
                    }
                    Err(Failure::Retry(msg)) => return Err(msg),
                }
                let ids = HashSet::from([job.record_id().to_string()]);
                self.outbox
                    .ack(&ids)
                    .map_err(|e| format!("cannot update the upload queue: {e}"))?;
                self.collect_blobs();
                if let Some(v) = self.versions.get() {
                    v.sweep();
                }
                if let (UploadJob::Save { .. }, Some(f)) = (&job, self.on_save_sent.get()) {
                    f();
                }
            }
        }
    }

    /// Keeps a refused save queued and schedules its next attempt.
    fn defer(&self, id: &str, msg: &str) {
        let mut deferred = lock_or_recover(&self.deferred);
        let d = deferred.entry(id.to_string()).or_insert(Deferred {
            failures: 0,
            at: Instant::now(),
        });
        d.failures += 1;
        let delay = backoff(d.failures);
        d.at = Instant::now() + delay;
        if d.failures == 1 || d.failures.is_power_of_two() {
            log::warn!(
                "remote: platform refused save {id} ({msg}) - kept, retrying in {}s",
                delay.as_secs()
            );
        }
    }

    fn send_blob(&self, client: &StationClient, sha256: &str) -> Result<(), Failure> {
        if !is_valid_sha256(sha256) {
            return Err(Failure::Drop(format!("invalid hash {sha256}")));
        }
        if client.has_upload(sha256).map_err(classify)? {
            return Ok(());
        }
        let path = self.blob_path(sha256);
        if !path.exists() {
            return Err(Failure::Drop(format!("file {sha256} is gone")));
        }
        client.put_upload(sha256, &path).map_err(classify)
    }

    fn send(&self, client: &StationClient, job: &UploadJob) -> Result<(), Failure> {
        for sha in job.blobs() {
            self.send_blob(client, sha)?;
        }
        match job {
            UploadJob::Screenshot { shot } => {
                client.post_screenshot(shot).map_err(classify)?;
                log::info!("remote: screenshot of '{}' uploaded", shot.game_id);
            }
            UploadJob::Save {
                player_id,
                game,
                save,
            } => {
                let versions = self.versions.get();
                let mut body = save.clone();
                if let Some(base) =
                    versions.and_then(|v| v.current_version(player_id, game, save.slot))
                {
                    body.base_version = base;
                }
                let version = client.put_save(game, &body).map_err(classify)?;
                log::info!(
                    "remote: save {} of '{game}' uploaded (version {version})",
                    save.slot
                );
                if let Some(v) = versions {
                    v.uploaded(player_id, game, version, save);
                }
            }
            UploadJob::CommonSave { game, save } => {
                let versions = self.versions.get();
                let mut body = save.clone();
                if let Some(base) = versions.and_then(|v| v.common_version(game, &save.preset)) {
                    body.base_version = base;
                }
                let version = client
                    .put_common_save(game, &body)
                    .map_err(classify_common)?;
                log::info!(
                    "remote: common save '{}' of '{game}' uploaded (version {version})",
                    save.preset
                );
                if let Some(v) = versions {
                    v.common_uploaded(game, version, save);
                }
            }
            UploadJob::PlayerEvent { event, .. } => {
                client.post_player_event(event).map_err(classify)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(dir: &Path) -> RemotePaths {
        RemotePaths::new(dir, &dir.join("games"))
    }

    #[test]
    fn jobs_serialise_with_their_wire_bodies() {
        let job = UploadJob::Save {
            player_id: "p1".into(),
            game: "ico".into(),
            save: SaveUpload {
                id: "e2a0".into(),
                session_id: "0b5d".into(),
                slot: 2,
                emulator: "pcsx2".into(),
                base_version: None,
                saved_at: "2026-10-25T19:58:00.000Z".into(),
                archive: false,
                files: vec![SaveFile {
                    name: "Mcd001.ps2".into(),
                    sha256: "a".repeat(64),
                    size: 3,
                }],
            },
        };
        let v = serde_json::to_value(&job).unwrap();
        assert_eq!(v["kind"], "save");
        assert_eq!(v["playerId"], "p1");
        assert!(v["save"]["baseVersion"].is_null());
        assert_eq!(v["save"]["slot"], 2);
        assert_eq!(v["save"]["sessionId"], "0b5d");
        assert_eq!(v["save"]["files"][0]["name"], "Mcd001.ps2");
        let back: UploadJob = serde_json::from_value(v).unwrap();
        assert_eq!(back, job);

        let shot = serde_json::to_value(ScreenshotUpload {
            id: "5d1f".into(),
            session_id: "0b5d".into(),
            game_id: "celeste".into(),
            taken_at: "t".into(),
            sha256: "b".repeat(64),
            size: 9,
        })
        .unwrap();
        for key in ["id", "sessionId", "gameId", "takenAt", "sha256", "size"] {
            assert!(shot.get(key).is_some(), "{key}");
        }
    }

    #[test]
    fn queued_files_are_kept_until_their_job_is_gone() {
        let dir = tempfile::TempDir::new().unwrap();
        let up = Uploads::new(&paths(dir.path()));
        let shot = dir.path().join("shot.jpg");
        std::fs::write(&shot, b"jpeg bytes").unwrap();
        up.enqueue_screenshot(&shot, "s1", "celeste", "t".into())
            .unwrap();
        assert!(!shot.exists(), "moved into the blob store");

        let card = dir.path().join("Mcd001.ps2");
        std::fs::write(&card, b"card").unwrap();
        let sha = sha256_file(&card).unwrap();
        up.enqueue_save(
            "p1",
            "ico",
            SaveUpload {
                id: "save-1".into(),
                session_id: "s1".into(),
                slot: 1,
                emulator: "pcsx2".into(),
                base_version: Some(3),
                saved_at: "t".into(),
                files: vec![],
                archive: false,
            },
            &[(
                card.clone(),
                SaveFile {
                    name: "Mcd001.ps2".into(),
                    sha256: sha.clone(),
                    size: 4,
                },
            )],
        )
        .unwrap();
        assert!(card.exists(), "save files are copied, not moved");
        assert!(up.has_pending_save("p1", "ico", 1));
        assert!(!up.has_pending_save("p1", "ico", 2));
        assert!(!up.has_pending_save("p1", "other", 1));
        assert_eq!(
            up.pending_players(),
            Some(HashSet::from(["p1".to_string()]))
        );
        assert_eq!(up.len(), 2);

        let blobs = paths(dir.path()).upload_blobs_dir();
        std::fs::write(blobs.join("stray"), b"x").unwrap();
        up.collect_blobs();
        let mut names: Vec<_> = std::fs::read_dir(&blobs)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(names.contains(&sha));

        up.outbox
            .ack(&HashSet::from(["save-1".to_string()]))
            .unwrap();
        up.collect_blobs();
        assert!(!blobs.join(&sha).exists());
        assert!(!up.has_pending_save("p1", "ico", 1));
    }

    #[test]
    fn screenshots_stop_queueing_at_the_bound_saves_never_do() {
        let dir = tempfile::TempDir::new().unwrap();
        let up = Uploads::new(&paths(dir.path()));
        for i in 0..MAX_QUEUED_SCREENSHOTS {
            up.outbox.append(&shot(&format!("s{i}"))).unwrap();
        }
        let file = dir.path().join("shot.jpg");
        std::fs::write(&file, b"jpeg").unwrap();
        let err = up
            .enqueue_screenshot(&file, "s", "g", "t".into())
            .unwrap_err();
        assert!(err.contains("queue is full"), "{err}");
        assert!(!file.exists(), "not left behind");

        let card = dir.path().join("Mcd001.ps2");
        std::fs::write(&card, b"card").unwrap();
        let sha = sha256_file(&card).unwrap();
        let entry = SaveFile {
            name: "Mcd001.ps2".into(),
            sha256: sha,
            size: 4,
        };
        let job = match save("save", "ico", 1) {
            UploadJob::Save { save, .. } => save,
            _ => unreachable!(),
        };
        up.enqueue_save("p1", "ico", job, &[(card, entry)]).unwrap();
        assert!(up.has_pending_save("p1", "ico", 1));
    }

    #[test]
    fn empty_screenshots_are_refused() {
        let dir = tempfile::TempDir::new().unwrap();
        let up = Uploads::new(&paths(dir.path()));
        let shot = dir.path().join("empty.jpg");
        std::fs::write(&shot, b"").unwrap();
        assert!(up.enqueue_screenshot(&shot, "s", "g", "t".into()).is_err());
        assert!(up.is_empty());
    }

    #[test]
    fn rejections_drop_and_outages_retry() {
        assert!(matches!(
            classify(ApiError::PlayerSessionUnknown),
            Failure::Drop(_)
        ));
        for code in [400, 404, 413, 415, 422] {
            assert!(matches!(
                classify(ApiError::Status(code, String::new())),
                Failure::Rejected(_)
            ));
        }
        // 507: the platform is out of space for now.
        for code in [503, 507] {
            for classify in [classify, classify_common] {
                assert!(matches!(
                    classify(ApiError::Status(code, String::new())),
                    Failure::Retry(_)
                ));
            }
        }
        assert!(matches!(
            classify(ApiError::Network("down".into())),
            Failure::Retry(_)
        ));
        assert!(matches!(
            classify(ApiError::Unauthorized),
            Failure::Retry(_)
        ));
    }

    fn save(id: &str, game: &str, slot: u8) -> UploadJob {
        UploadJob::Save {
            player_id: "p1".into(),
            game: game.into(),
            save: SaveUpload {
                id: id.into(),
                session_id: "s1".into(),
                slot,
                emulator: "pcsx2".into(),
                base_version: None,
                saved_at: "t".into(),
                files: vec![],
                archive: false,
            },
        }
    }

    fn shot(id: &str) -> UploadJob {
        UploadJob::Screenshot {
            shot: ScreenshotUpload {
                id: id.into(),
                session_id: "s1".into(),
                game_id: "ico".into(),
                taken_at: "t".into(),
                sha256: "a".repeat(64),
                size: 1,
            },
        }
    }

    #[test]
    fn a_refused_save_waits_without_holding_up_the_queue() {
        let now = Instant::now();
        let jobs = vec![
            save("old", "ico", 1),
            shot("shot"),
            save("newer", "ico", 1),
            save("other-slot", "ico", 2),
            save("other-game", "sotc", 1),
        ];
        let ids = |due: Vec<UploadJob>| -> Vec<String> {
            due.iter().map(|j| j.record_id().to_string()).collect()
        };
        assert_eq!(ids(due_jobs(jobs.clone(), &HashMap::new(), now)).len(), 5);

        let waiting = HashMap::from([(
            "old".to_string(),
            Deferred {
                failures: 1,
                at: now + Duration::from_secs(30),
            },
        )]);
        // The newer save of the same slot must not overtake the refused one.
        assert_eq!(
            ids(due_jobs(jobs.clone(), &waiting, now)),
            ["shot", "other-slot", "other-game"]
        );
        // Once its time has come, both are due again, in order.
        assert_eq!(
            ids(due_jobs(jobs, &waiting, now + Duration::from_secs(31))),
            ["old", "shot", "newer", "other-slot", "other-game"]
        );
    }

    fn common(id: &str, game: &str, preset: &str) -> UploadJob {
        UploadJob::CommonSave {
            game: game.into(),
            save: CommonSaveUpload {
                id: id.into(),
                preset: preset.into(),
                base_version: 0,
                saved_at: "t".into(),
                files: vec![],
            },
        }
    }

    #[test]
    fn common_saves_serialise_with_their_wire_body() {
        let job = UploadJob::CommonSave {
            game: "celeste".into(),
            save: CommonSaveUpload {
                id: "4c1e".into(),
                preset: "save-presets/chapter-3".into(),
                base_version: 7,
                saved_at: "2026-11-02T21:40:00.000Z".into(),
                files: vec![SaveFile {
                    name: "Saves/slot1.sav".into(),
                    sha256: "a".repeat(64),
                    size: 4096,
                }],
            },
        };
        let v = serde_json::to_value(&job).unwrap();
        assert_eq!(v["kind"], "commonSave");
        assert_eq!(v["game"], "celeste");
        let body = &v["save"];
        assert_eq!(body["id"], "4c1e");
        assert_eq!(body["preset"], "save-presets/chapter-3");
        assert_eq!(body["baseVersion"], 7);
        assert_eq!(body["savedAt"], "2026-11-02T21:40:00.000Z");
        assert_eq!(body["files"][0]["sha256"], "a".repeat(64));
        assert_eq!(serde_json::from_value::<UploadJob>(v).unwrap(), job);
        // Queues written by older launchers still load.
        let old: UploadJob = serde_json::from_str(
            r#"{"kind":"save","playerId":"p1","game":"ico","save":{"id":"x","sessionId":"s",
            "slot":1,"emulator":"files","baseVersion":null,"savedAt":"t","files":[]}}"#,
        )
        .unwrap();
        assert_eq!(old.record_id(), "x");
    }

    #[test]
    fn a_queued_common_save_makes_the_station_copy_the_newest() {
        let dir = tempfile::TempDir::new().unwrap();
        let up = Uploads::new(&paths(dir.path()));
        let file = dir.path().join("slot1.sav");
        std::fs::write(&file, b"progress").unwrap();
        let sha = sha256_file(&file).unwrap();
        let job = match common("c1", "celeste", "presets/all") {
            UploadJob::CommonSave { save, .. } => save,
            _ => unreachable!(),
        };
        up.enqueue_common_save(
            "celeste",
            job,
            &[(
                file.clone(),
                SaveFile {
                    name: "Saves/slot1.sav".into(),
                    sha256: sha.clone(),
                    size: 8,
                },
            )],
        )
        .unwrap();
        assert!(up.has_pending_common_save("celeste", "presets/all"));
        assert!(!up.has_pending_common_save("celeste", "presets/other"));
        assert!(!up.has_pending_common_save("other", "presets/all"));
        assert!(!up.has_pending_save("", "celeste", 1), "nobody's save");
        assert_eq!(up.pending_players(), Some(HashSet::new()));
        assert!(paths(dir.path()).upload_blobs_dir().join(&sha).exists());
    }

    #[test]
    fn common_saves_are_dropped_only_when_the_platform_can_never_take_them() {
        for code in [400, 404] {
            assert!(matches!(
                classify_common(ApiError::Status(code, String::new())),
                Failure::Drop(_)
            ));
        }
        for code in [413, 415, 422] {
            assert!(matches!(
                classify_common(ApiError::Status(code, String::new())),
                Failure::Rejected(_)
            ));
        }
        assert!(matches!(
            classify_common(ApiError::Status(503, String::new())),
            Failure::Retry(_)
        ));
        assert!(matches!(
            classify_common(ApiError::Network("down".into())),
            Failure::Retry(_)
        ));
    }

    #[test]
    fn later_versions_of_a_common_save_wait_for_a_refused_one() {
        let now = Instant::now();
        let jobs = vec![
            common("old", "celeste", "presets/all"),
            save("player", "celeste", 1),
            common("newer", "celeste", "presets/all"),
            common("other-preset", "celeste", "presets/b"),
        ];
        let waiting = HashMap::from([(
            "old".to_string(),
            Deferred {
                failures: 1,
                at: now + Duration::from_secs(30),
            },
        )]);
        let ids: Vec<String> = due_jobs(jobs, &waiting, now)
            .iter()
            .map(|j| j.record_id().to_string())
            .collect();
        assert_eq!(ids, ["player", "other-preset"]);
    }
}
