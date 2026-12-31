// SPDX-License-Identifier: GPL-3.0-or-later
//! The signed-in player's saved progress, in one of two forms:
//!
//! - **save files** (`saves` in the manifest, any kind of game): one save
//!   per player and game, the files the game's rules name
//!   ([`crate::save_files`]);
//! - **memory-card slots** for PCSX2 and DuckStation (the `personal-save`
//!   launch option; shared and preset cards are [`crate::memory_cards`]).
//!
//! Both are kept under `<appdata>/remote/players/<player id>/saves/<game>/
//! <slot>/`, save files in slot 1.
//!
//! ## The station's copy
//!
//! Nothing is downloaded at sign-in. Every launch on a player's save asks the
//! platform for its newest version and downloads what the station's copy
//! lacks ([`Saves::ensure_current`]). When the platform can't be asked, the
//! launch is refused - a player must never start on a blank or outdated save
//! that would then replace their newer one - unless this station's copy is
//! known to be the newest: it is still waiting to upload, or was checked
//! since the player signed in.
//!
//! The copies outlive the sign-out, so that a returning player needs no
//! download. One unused for [`KEEP_UNUSED`] is deleted ([`Saves::sweep`]),
//! but never while it holds progress the platform hasn't got. Those of a
//! player whose data was deleted on the platform go in any case
//! ([`Saves::forget_deleted_players`]).
//!
//! ## Putting it in place
//!
//! For memory cards, the emulator's memory-card folder is pointed at the
//! slot's folder ([`MemoryCards::mount`]).
//!
//! Save files are exchanged for the length of a launch: the station's own
//! files are moved to `<appdata>/remote/guest-saves/`, the player's are
//! linked into the game's save folder (symbolic links, one per file: other
//! files in that folder are the station's), and when the game ends what it
//! left is collected and the station's files go back
//! ([`Saves::prepare_files`], [`Phase`]). Games that save by writing a new
//! file over the old one replace the link, and new saves are no links at
//! all, so collecting takes both.
//!
//! When the game exits, a changed save is queued for upload
//! ([`super::uploads`]).
//!
//! Cards the platform hasn't got are never overwritten. The mounted slot is
//! recorded on disk for as long as a game runs on it, so after a crash,
//! restart or power cut [`Saves::recover`] queues what changed at the next
//! start. And every slot's record keeps the files it held when it was last
//! in step with the platform: a sync that finds anything else in the folder
//! uploads it instead of downloading over it (the platform keeps the version
//! it replaces in the slot's history).
//!
//! Downloads run without holding the lock; the folder is only replaced if
//! nothing touched the slot meanwhile.
//!
//! ## Common saves
//!
//! A prepared save with `keepProgress` is nobody's: one per game and preset,
//! on every station ([`common`]). It is put in place and collected like a
//! player's save files - copied, never linked - and queued for upload
//! (`PUT /common-saves/{slug}`) when it changed.

mod common;

use super::client::{ApiError, StationClient, MAX_UPLOAD_BYTES};
use super::model::{
    io_err, is_valid_sha256, now_iso, read_json, remove_dir_all_if_exists, remove_file_durable,
    sha256_file, syncfs, write_json_atomic, RemotePaths,
};
use super::player::{PlayerState, RemoteSave};
use super::uploads::{CommonSaveUpload, SaveFile, SaveUpload, SaveVersions, Uploads};
use crate::memory_cards::{is_valid_card_name, Emulator, MemoryCards, STORED_SLOTS};
use crate::save_files::{self, Matcher, OffLimits};
use crate::util::lock_or_recover;
pub use common::{encode_preset, is_valid_preset_key};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

/// Server-side bound on the files of one save.
const MAX_FILES: usize = 16;

/// The same for save files, and their total size.
const MAX_TREE_FILES: usize = 256;
const MAX_TREE_BYTES: u64 = 256 * 1024 * 1024;

/// The `emulator` of a save made of the game's own files.
const FILES_KIND: &str = "files";

/// How long the station keeps its copy of a save nobody plays on.
const KEEP_UNUSED: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// Server-side bound on the players of one `POST /forgotten-players`.
const MAX_ASKED_PLAYERS: usize = 5000;

/// How a game keeps its players' progress.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveKind {
    /// Three memory-card slots, mounted as the emulator's card folder.
    Cards(Emulator),
    /// One save: the files named by the manifest's `saves`.
    Files,
}

impl SaveKind {
    fn as_str(self) -> &'static str {
        match self {
            SaveKind::Cards(e) => e.as_str(),
            SaveKind::Files => FILES_KIND,
        }
    }

    fn snapshot(self, dir: &Path) -> std::io::Result<Snapshot> {
        match self {
            SaveKind::Cards(_) => snapshot(dir),
            SaveKind::Files => snapshot_tree(dir),
        }
    }

    fn accepts(self, name: &str) -> bool {
        match self {
            SaveKind::Cards(_) => is_valid_card_name(name),
            SaveKind::Files => save_files::is_valid_save_path(name),
        }
    }

    fn max_files(self) -> usize {
        match self {
            SaveKind::Cards(_) => MAX_FILES,
            SaveKind::Files => MAX_TREE_FILES,
        }
    }
}

/// Player ids become folder names.
fn is_valid_player_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// name → (sha256, size) of the memory-card files in `dir`. Subfolders,
/// hidden files and oversized files are not part of a save. More than
/// [`MAX_FILES`] cards is an error rather than a partial save: uploading
/// some of them would let a later download delete the others.
pub fn snapshot(dir: &Path) -> std::io::Result<BTreeMap<String, (String, u64)>> {
    let mut out = BTreeMap::new();
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
        Err(e) => return Err(e),
    };
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let meta = entry.metadata()?;
        if !meta.is_file() || !is_valid_card_name(&name) {
            continue;
        }
        if meta.len() > MAX_UPLOAD_BYTES {
            log::warn!("remote: {name} is too large to sync - skipped");
            continue;
        }
        out.insert(name, (sha256_file(&entry.path())?, meta.len()));
    }
    if out.len() > MAX_FILES {
        return Err(std::io::Error::other(format!(
            "{} memory cards - a save holds at most {MAX_FILES}; move the others out",
            out.len()
        )));
    }
    Ok(out)
}

type Snapshot = BTreeMap<String, (String, u64)>;

/// relative path → (sha256, size) of every file below `dir`.
fn snapshot_tree(dir: &Path) -> std::io::Result<Snapshot> {
    save_files::list_tree(dir)
        .map_err(std::io::Error::other)?
        .into_iter()
        .map(|rel| {
            let path = dir.join(&rel);
            let size = std::fs::metadata(&path)?.len();
            Ok((rel, (sha256_file(&path)?, size)))
        })
        .collect()
}

/// name → sha256 of a snapshot.
fn hashes(snapshot: &Snapshot) -> BTreeMap<String, String> {
    snapshot
        .iter()
        .map(|(name, (sha256, _))| (name.clone(), sha256.clone()))
        .collect()
}

fn remote_hashes(save: &RemoteSave) -> BTreeMap<String, String> {
    by_name(&save.files)
}

fn by_name(files: &[SaveFile]) -> BTreeMap<String, String> {
    files
        .iter()
        .map(|f| (f.name.clone(), f.sha256.clone()))
        .collect()
}

/// The station's record of one slot.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LocalSave {
    /// Platform version the folder holds (or is based on); `None` = the
    /// slot was empty.
    version: Option<u64>,
    /// name → sha256 of what the folder held when it was last in step with
    /// the platform: downloaded, or its upload confirmed. Anything else in
    /// the folder is progress the platform hasn't got. Missing in records of
    /// older launchers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    files: Option<BTreeMap<String, String>>,
    /// Last launch, download or upload (Unix seconds); missing in records of
    /// older launchers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    used_at: Option<u64>,
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct LocalState {
    /// game → slot → record.
    #[serde(default)]
    games: BTreeMap<String, BTreeMap<u8, LocalSave>>,
}

impl LocalState {
    fn get(&self, game: &str, slot: u8) -> Option<&LocalSave> {
        self.games.get(game).and_then(|s| s.get(&slot))
    }

    fn entry(&mut self, game: &str, slot: u8) -> &mut LocalSave {
        self.games
            .entry(game.to_string())
            .or_default()
            .entry(slot)
            .or_default()
    }

    /// The folder holds `files`, platform version `version`.
    fn set(&mut self, game: &str, slot: u8, version: Option<u64>, files: BTreeMap<String, String>) {
        *self.entry(game, slot) = LocalSave {
            version,
            files: Some(files),
            used_at: Some(unix_now()),
        };
    }
}

/// What a sync does with one slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Plan {
    /// The folder holds the platform's save.
    UpToDate,
    /// The platform has no save (any more): empty the folder.
    Clear,
    Download,
    /// The folder holds progress the platform never got.
    Upload,
    /// The folder holds cards that may or may not be progress (an older
    /// launcher's record), and the platform has a newer version: keep them
    /// in the slot's history, then download.
    Archive,
}

/// Decides the sync of one slot from the station's record of it, the cards
/// in its folder and the platform's save. A folder that differs from what
/// was last in step with the platform is uploaded, never overwritten - a
/// game that ended in a crash or power cut before its cards were queued.
fn plan_sync(
    record: Option<&LocalSave>,
    local: &BTreeMap<String, String>,
    remote: Option<&RemoteSave>,
) -> Plan {
    let remote_files = remote.map(remote_hashes).unwrap_or_default();
    if *local == remote_files {
        return Plan::UpToDate;
    }
    let synced = match record {
        Some(LocalSave {
            files: Some(files), ..
        }) => Some(files.clone()),
        // An older launcher's record: only the version is known.
        Some(r) if r.version == remote.map(|s| s.version) => Some(remote_files),
        Some(_) => None,
        // No record but cards in the folder: the record was lost.
        None => Some(BTreeMap::new()),
    };
    match synced {
        Some(s) if !local.is_empty() && s != *local => return Plan::Upload,
        None if !local.is_empty() && remote.is_some() => return Plan::Archive,
        _ => {}
    }
    if remote.is_some() {
        Plan::Download
    } else {
        Plan::Clear
    }
}

/// A (player, game, slot) key.
type SlotKey = (String, String, u8);

fn key(player_id: &str, game: &str, slot: u8) -> SlotKey {
    (player_id.to_string(), game.to_string(), slot)
}

/// The emulator session a player's slot is mounted for. Also kept on disk
/// (`<appdata>/remote/mounted-save.json`) from right before the emulator is
/// pointed at the slot until its cards are queued: one left over at startup
/// means the launcher stopped mid-game.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ActiveSave {
    player_id: String,
    session_id: String,
    game: String,
    slot: u8,
    emulator: String,
    /// The cards (or save files) when the game started.
    baseline: Snapshot,
    /// For save files: where they are in place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    files: Option<FileMount>,
    /// For a common save (no player): its preset. Missing in records of
    /// older launchers, which never mounted one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    common: Option<String>,
}

/// How far exchanging the station's save files for the player's got. On disk
/// before each step, so whatever is interrupted can be taken back without
/// mistaking one's files for the other's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Phase {
    /// The station's files are moving out; what is left in the folder is theirs.
    Stashing,
    /// The player's files are being copied in: nothing new in them yet.
    Filling,
    /// The game runs (or ran) on the player's files.
    Mounted,
    /// Collected: the player's files are being removed.
    Clearing,
    /// The station's files are moving back.
    Returning,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileMount {
    root: PathBuf,
    rules: Vec<String>,
    off_limits: OffLimits,
    phase: Phase,
}

/// Whether the save files of a game that was cut off, or couldn't be taken
/// back when it ended, are still in `games/<id>`. The package has to stay
/// until [`Saves::recover`] or [`Saves::settle`] took them out.
pub(super) fn files_in_package(paths: &RemotePaths, id: &str) -> bool {
    let active: ActiveSave = match read_json(&paths.mounted_save()) {
        Ok(Some(active)) => active,
        Ok(None) => return false,
        // Could be any package. `recover` drops such a record.
        Err(_) => return true,
    };
    let package = package_dir(paths, id);
    active.game == id
        && active
            .files
            .is_some_and(|m| m.root.starts_with(&package) || package.starts_with(&m.root))
}

/// `games/<id>` as a mount's `root` (without links) begins inside it, whether
/// the package is there or not.
fn package_dir(paths: &RemotePaths, id: &str) -> PathBuf {
    let games = paths.games.canonicalize();
    games.unwrap_or_else(|_| paths.games.clone()).join(id)
}

/// Where a game keeps its save files on this station, for one launch.
///
/// With [`FileSource::New`] and [`FileSource::Preset`] also used without a
/// player, and without remote management at all.
pub struct FileTarget {
    pub root: PathBuf,
    pub rules: Vec<String>,
    pub off_limits: OffLimits,
}

/// A player's slot with progress the platform hasn't got yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedSlot {
    pub player_id: String,
    pub slot: u8,
}

/// The signed-in player as far as the launch path is concerned.
pub struct SaveOwner<'a> {
    pub player_id: &'a str,
    pub session_id: &'a str,
    pub token: &'a str,
}

pub struct Saves {
    paths: RemotePaths,
    cloud_saves: bool,
    uploads: Arc<Uploads>,
    cards: Arc<MemoryCards>,
    /// Installed games that keep a player's progress.
    personal_games: Mutex<HashMap<String, SaveKind>>,
    /// Serialises every change to the folders and state files.
    lock: Mutex<()>,
    /// Slots whose copy here was the platform's newest version when last
    /// compared, this sign-in.
    known: Mutex<HashSet<SlotKey>>,
    active: Mutex<Option<ActiveSave>>,
    /// Player whose folders must stay (signed in right now).
    signed_in: Mutex<Option<String>>,
    /// The platform, for common saves; unset without remote management
    /// (they then stay on the station).
    client: OnceLock<StationClient>,
}

fn is_valid_slot(slot: u8) -> bool {
    (1..=STORED_SLOTS).contains(&slot)
}

/// What the save folder holds when the game starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileSource<'a> {
    /// The owner's save.
    Own,
    /// Nothing. What comes of it is the owner's newest save, if there is an
    /// owner; their earlier one stays in the platform's history.
    New,
    /// This folder's files. Never kept.
    Preset(&'a Path),
    /// The game's common save of this preset (`key`): the station's copy of
    /// its newest version, or `preset`'s files when there is none. Kept for
    /// the next player, whoever plays.
    Common { preset: &'a Path, key: &'a str },
}

impl Saves {
    pub fn new(
        paths: RemotePaths,
        cloud_saves: bool,
        uploads: Arc<Uploads>,
        cards: Arc<MemoryCards>,
        personal_games: HashMap<String, SaveKind>,
    ) -> Arc<Self> {
        Arc::new(Self {
            paths,
            cloud_saves,
            uploads,
            cards,
            personal_games: Mutex::new(personal_games),
            lock: Mutex::new(()),
            known: Mutex::new(HashSet::new()),
            active: Mutex::new(None),
            signed_in: Mutex::new(None),
            client: OnceLock::new(),
        })
    }

    /// Common saves are synced with the platform through `client`.
    pub fn set_client(&self, client: StationClient) {
        let _ = self.client.set(client);
    }

    /// The installed games that keep a player's progress, after the library
    /// changed.
    pub fn set_personal_games(&self, games: HashMap<String, SaveKind>) {
        *lock_or_recover(&self.personal_games) = games;
    }

    /// Whether a game's save is mounted: between [`Self::prepare`] (or its
    /// file counterpart) and [`Self::finish`], which still has to put the
    /// station's files back into the package.
    pub fn is_mounted(&self) -> bool {
        let _guard = lock_or_recover(&self.lock);
        lock_or_recover(&self.active).is_some()
    }

    pub fn cloud_saves(&self) -> bool {
        self.cloud_saves
    }

    fn player_dir(&self, player_id: &str) -> PathBuf {
        self.paths.players_dir().join(player_id)
    }

    fn slot_dir(&self, player_id: &str, game: &str, slot: u8) -> PathBuf {
        self.player_dir(player_id)
            .join("saves")
            .join(game)
            .join(slot.to_string())
    }

    fn state_path(&self, player_id: &str) -> PathBuf {
        self.player_dir(player_id).join("saves.json")
    }

    fn load_state(&self, player_id: &str) -> LocalState {
        read_json(&self.state_path(player_id))
            .unwrap_or_else(|e| {
                log::warn!("remote: {e} - starting over");
                None
            })
            .unwrap_or_default()
    }

    fn store_state(&self, player_id: &str, state: &LocalState) -> Result<(), String> {
        let path = self.state_path(player_id);
        write_json_atomic(&path, state).map_err(io_err("cannot write", &path))
    }

    /// [`Self::store_state`] for what can be done without.
    fn try_store_state(&self, player_id: &str, state: &LocalState) {
        if let Err(e) = self.store_state(player_id, state) {
            log::warn!("remote: cannot record the saves of player {player_id}: {e}");
        }
    }

    /// A player signed in (`Some`) or out (`None`): forget what was known.
    pub fn set_player(&self, player_id: Option<&str>) {
        lock_or_recover(&self.known).clear();
        *lock_or_recover(&self.signed_in) = player_id.map(String::from);
        self.sweep();
    }

    /// The platform's saves changed (played elsewhere, restored on the
    /// website): copies that are no longer the newest aren't known any more.
    pub fn forget_outdated(&self, state: &PlayerState) {
        if !is_valid_player_id(&state.player.id) {
            return;
        }
        let _guard = lock_or_recover(&self.lock);
        let local = self.load_state(&state.player.id);
        let known = lock_or_recover(&self.known).clone();
        let outdated: Vec<SlotKey> = known
            .into_iter()
            .filter(|(player, game, slot)| {
                *player == state.player.id
                    && !self.in_use(player, game, *slot)
                    && local.get(game, *slot).and_then(|s| s.version)
                        != find(state, game, *slot).map(|s| s.version)
            })
            .collect();
        let mut known = lock_or_recover(&self.known);
        for slot in &outdated {
            known.remove(slot);
        }
    }

    fn is_known(&self, player_id: &str, game: &str, slot: u8) -> bool {
        lock_or_recover(&self.known).contains(&key(player_id, game, slot))
    }

    fn mark_known(&self, player_id: &str, game: &str, slot: u8) {
        lock_or_recover(&self.known).insert(key(player_id, game, slot));
    }

    /// The station's copy is no longer one to start on when the platform
    /// can't be asked.
    fn forget_known(&self, player_id: &str, game: &str, slot: u8) {
        lock_or_recover(&self.known).remove(&key(player_id, game, slot));
    }

    /// A running emulator or a queued upload: the station's copy of the slot
    /// is the newest one. Call with `lock` held.
    fn in_use(&self, player_id: &str, game: &str, slot: u8) -> bool {
        lock_or_recover(&self.active)
            .as_ref()
            .is_some_and(|a| a.player_id == player_id && a.game == game && a.slot == slot)
            || self.uploads.has_pending_save(player_id, game, slot)
    }

    fn write_mount(&self, active: &ActiveSave) -> Result<(), String> {
        let path = self.paths.mounted_save();
        write_json_atomic(&path, active).map_err(io_err("cannot write", &path))
    }

    fn clear_mount(&self) {
        syncfs(&self.paths.dir);
        let path = self.paths.mounted_save();
        if let Err(e) = remove_file_durable(&path) {
            log::warn!("remote: cannot remove {}: {e}", path.display());
        }
    }

    /// Queues the cards in `dir` (`after`) as a new version of the slot. They
    /// count as progress the platform hasn't got until it says it has
    /// ([`SaveVersions::uploaded`]). Call with `lock` held.
    #[allow(clippy::too_many_arguments)]
    fn queue_upload(
        &self,
        state: &mut LocalState,
        player_id: &str,
        session_id: &str,
        game: &str,
        slot: u8,
        emulator: &str,
        dir: &Path,
        after: &Snapshot,
        archive: bool,
    ) -> Result<(), String> {
        // At most MAX_FILES: `snapshot` refuses more.
        let entries: Vec<(PathBuf, SaveFile)> = after
            .iter()
            .map(|(name, (sha256, size))| {
                (
                    dir.join(name),
                    SaveFile {
                        name: name.clone(),
                        sha256: sha256.clone(),
                        size: *size,
                    },
                )
            })
            .collect();
        let record = state.entry(game, slot);
        record.files.get_or_insert_default();
        record.used_at = Some(unix_now());
        let base_version = record.version;
        self.store_state(player_id, state)?;
        let save = SaveUpload {
            id: uuid::Uuid::new_v4().to_string(),
            session_id: session_id.to_string(),
            slot,
            emulator: emulator.to_string(),
            base_version,
            saved_at: now_iso(),
            files: Vec::new(),
            archive,
        };
        self.uploads.enqueue_save(player_id, game, save, &entries)
    }

    /// Syncs one slot of `owner`. A `download` runs without the lock; the
    /// folder is only replaced when nothing touched the slot meanwhile,
    /// otherwise the sync starts over.
    fn sync_one(
        &self,
        owner: &SaveOwner<'_>,
        game: &str,
        slot: u8,
        remote: Option<&RemoteSave>,
        download: Download<'_>,
    ) -> Result<(), String> {
        let (player_id, session_id) = (owner.player_id, owner.session_id);
        let kind = *lock_or_recover(&self.personal_games)
            .get(game)
            .ok_or("the game keeps no player saves")?;
        let dir = self.slot_dir(player_id, game, slot);
        for _ in 0..3 {
            let (save, local, record) = {
                let _guard = lock_or_recover(&self.lock);
                if self.newest_is_here(player_id, game, slot)? {
                    return Ok(());
                }
                let mut state = self.load_state(player_id);
                let local = kind
                    .snapshot(&dir)
                    .map_err(|e| format!("{}: {e}", dir.display()))?;
                let record = state.get(game, slot).cloned();
                match (plan_sync(record.as_ref(), &hashes(&local), remote), remote) {
                    (Plan::Download, Some(save)) => {
                        self.forget_known(player_id, game, slot);
                        (save, local, record)
                    }
                    (Plan::UpToDate, _) => {
                        state.set(game, slot, remote.map(|s| s.version), hashes(&local));
                        self.store_state(player_id, &state)?;
                        self.mark_known(player_id, game, slot);
                        return Ok(());
                    }
                    (plan @ (Plan::Upload | Plan::Archive), _) => {
                        let archive = plan == Plan::Archive;
                        let emulator = match (kind, remote) {
                            (SaveKind::Cards(_), Some(s)) => s.emulator.clone(),
                            _ => kind.as_str().to_string(),
                        };
                        if archive {
                            log::info!(
                                "remote: keeping save {slot} of '{game}' in its history before \
                                 loading the platform's newer version"
                            );
                        } else {
                            log::warn!(
                                "remote: save {slot} of '{game}' holds cards the platform never \
                                 got - uploading them instead of downloading over them"
                            );
                        }
                        self.queue_upload(
                            &mut state, player_id, session_id, game, slot, &emulator, &dir, &local,
                            archive,
                        )?;
                        if archive {
                            // Their copy is queued: now the download.
                            let version = state.entry(game, slot).version;
                            state.set(game, slot, version, hashes(&local));
                            self.store_state(player_id, &state)?;
                            continue;
                        }
                        self.mark_known(player_id, game, slot);
                        return Ok(());
                    }
                    // (A download always has a platform save: this is Clear.)
                    (Plan::Clear | Plan::Download, _) => {
                        remove_whole(&dir).map_err(io_err("cannot clear", &dir))?;
                        state.set(game, slot, None, BTreeMap::new());
                        self.store_state(player_id, &state)?;
                        self.mark_known(player_id, game, slot);
                        return Ok(());
                    }
                }
            };
            let incoming = fetch(&dir, &save.files, &local, kind, download)?;
            let _guard = lock_or_recover(&self.lock);
            let mut state = self.load_state(player_id);
            let untouched = !self.in_use(player_id, game, slot)
                && state.get(game, slot) == record.as_ref()
                && kind.snapshot(&dir).is_ok_and(|now| now == local);
            if !untouched {
                discard(&incoming);
                continue;
            }
            if lock_or_recover(&self.signed_in).as_deref() != Some(player_id) {
                discard(&incoming);
                return Err("the player signed out".into());
            }
            state.set(game, slot, Some(save.version), remote_hashes(save));
            commit(&dir, &incoming, &save.files, &local, || {
                self.store_state(player_id, &state)
            })
            .inspect_err(|_| discard(&incoming))?;
            self.mark_known(player_id, game, slot);
            return Ok(());
        }
        Err("the slot kept changing during the download - try again".into())
    }

    /// Whether the station's copy is ahead of the platform's: waiting to
    /// upload. Call with `lock` held.
    fn newest_is_here(&self, player_id: &str, game: &str, slot: u8) -> Result<bool, String> {
        if !self.in_use(player_id, game, slot) {
            return Ok(false);
        }
        // Its copy was given up (too large to keep) with an earlier version
        // still in the queue: neither side has a save to start from yet.
        if !self.slot_dir(player_id, game, slot).exists() {
            return Err("the player's last save is still being uploaded".into());
        }
        self.mark_known(player_id, game, slot);
        Ok(true)
    }

    /// Makes the station's copy of the slot the player's newest save, asking
    /// the platform every time. A save that isn't here in time
    /// ([`LaunchLimits`](super::client::LaunchLimits)) is not taken.
    fn ensure_current(
        &self,
        client: &StationClient,
        owner: &SaveOwner<'_>,
        game: &str,
        slot: u8,
    ) -> Result<(), String> {
        {
            let _guard = lock_or_recover(&self.lock);
            if self.newest_is_here(owner.player_id, game, slot)? {
                return Ok(());
            }
        }
        let until = Instant::now() + client.launch.save;
        let state = match client.player_for_launch(owner.token) {
            Ok(state) => state,
            Err(ApiError::PlayerSessionEnded(_)) => return Err("the player session ended".into()),
            Err(e) if self.is_known(owner.player_id, game, slot) => {
                log::warn!(
                    "remote: cannot check for a newer save of '{game}' ({e}) - using the one \
                     checked earlier this sign-in"
                );
                return Ok(());
            }
            Err(e) => return Err(e.to_string()),
        };
        let remote = find(&state, game, slot);
        self.sync_one(owner, game, slot, remote, &|sha, dest| {
            client.fetch_player_blob(owner.token, sha, dest, until)
        })
    }

    /// The slot is being played: its copy stays for another
    /// [`KEEP_UNUSED`]. Call with `lock` held.
    fn touch(&self, player_id: &str, game: &str, slot: u8) {
        let mut state = self.load_state(player_id);
        if state.get(game, slot).is_some() {
            state.entry(game, slot).used_at = Some(unix_now());
            self.try_store_state(player_id, &state);
        }
    }

    /// Called right before an emulator game is spawned on the player's
    /// `slot`: mounts that slot's folder, refusing when its state is unknown.
    pub fn prepare(
        &self,
        client: &StationClient,
        owner: SaveOwner<'_>,
        game: &str,
        emulator: Emulator,
        slot: u8,
    ) -> Result<(), String> {
        *lock_or_recover(&self.active) = None;
        if !self.cloud_saves {
            return Err("cloud saves are off on this station".into());
        }
        if !is_valid_player_id(owner.player_id)
            || !crate::games::is_valid_game_id(game)
            || !is_valid_slot(slot)
        {
            return Err("invalid player, game or slot".into());
        }
        self.ensure_current(client, &owner, game, slot)?;
        let _guard = lock_or_recover(&self.lock);
        self.check_nothing_left()?;
        self.touch(owner.player_id, game, slot);
        let dir = self.slot_dir(owner.player_id, game, slot);
        std::fs::create_dir_all(&dir).map_err(io_err("cannot create", &dir))?;
        let baseline = snapshot(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let active = ActiveSave {
            player_id: owner.player_id.to_string(),
            session_id: owner.session_id.to_string(),
            game: game.to_string(),
            slot,
            emulator: emulator.as_str().to_string(),
            baseline,
            files: None,
            common: None,
        };
        // On disk before the emulator can write a single byte to the slot.
        self.write_mount(&active)?;
        if let Err(e) = self.cards.mount(emulator, Some(&dir)) {
            self.clear_mount();
            return Err(e);
        }
        *lock_or_recover(&self.active) = Some(active);
        Ok(())
    }

    /// Called right before a game with save files is spawned: exchanges the
    /// station's files in `target` for those of `source`. `owner` is the
    /// player whose save it is (or becomes); without one, progress is thrown
    /// away. The owner's save is linked, so that it stays in the station's
    /// copy of it; a preset is copied, so that nobody changes it. Refused when the owner's save isn't known, so that nobody
    /// starts over by accident and then replaces their progress.
    pub fn prepare_files(
        &self,
        owner: Option<(&StationClient, SaveOwner<'_>)>,
        game: &str,
        target: FileTarget,
        source: FileSource<'_>,
    ) -> Result<(), String> {
        if !crate::games::is_valid_game_id(game) {
            return Err("invalid game".into());
        }
        let slot = 1;
        let owner = owner.filter(|_| matches!(source, FileSource::Own | FileSource::New));
        if let FileSource::Common { key, .. } = source {
            if !is_valid_preset_key(key) {
                return Err("invalid preset".into());
            }
            self.ensure_common(game, key);
        }
        if let Some((client, owner)) = &owner {
            if !is_valid_player_id(owner.player_id) {
                return Err("invalid player".into());
            }
            self.ensure_current(client, owner, game, slot)?;
        }
        let matcher = Matcher::parse(&target.rules)?;
        let _guard = lock_or_recover(&self.lock);
        self.check_nothing_left()?;
        if let Some((_, owner)) = &owner {
            self.touch(owner.player_id, game, slot);
        }
        let dir = match (source, &owner) {
            (FileSource::Own, Some((_, owner))) => Some(self.slot_dir(owner.player_id, game, slot)),
            (FileSource::Own, None) => return Err("nobody is signed in".into()),
            (FileSource::New, _) => None,
            (FileSource::Preset(folder), _) => Some(folder.to_path_buf()),
            (FileSource::Common { preset, key }, _) => {
                let copy = self.common_copy(game, key);
                Some(if copy.is_dir() {
                    copy
                } else {
                    preset.to_path_buf()
                })
            }
        };
        let stored = match &dir {
            Some(dir) => snapshot_tree(dir).map_err(|e| format!("{}: {e}", dir.display()))?,
            None => Snapshot::new(),
        };
        // Left by a mount whose record was lost.
        self.set_stash_aside("without a record of their game")?;
        std::fs::create_dir_all(&target.root).map_err(io_err("cannot create", &target.root))?;
        let root = target
            .root
            .canonicalize()
            .map_err(io_err("cannot open", &target.root))?;
        // A save made under other rules: what they no longer name stays in
        // the version history.
        let baseline: Snapshot = stored
            .into_iter()
            .filter(|(rel, _)| matcher.matches(rel) && !target.off_limits.covers(&root.join(rel)))
            .collect();
        let from_package = match source {
            FileSource::Preset(folder) => Some(folder),
            FileSource::Common { preset, .. } if dir.as_deref() == Some(preset) => Some(preset),
            _ => None,
        };
        if let (Some(folder), true) = (from_package, baseline.is_empty()) {
            return Err(format!(
                "the preset {} has no file the save rules include",
                folder.display()
            ));
        }
        let (player_id, session_id) = owner
            .map(|(_, o)| (o.player_id.to_string(), o.session_id.to_string()))
            .unwrap_or_default();
        let mut active = ActiveSave {
            player_id,
            session_id,
            game: game.to_string(),
            slot,
            emulator: FILES_KIND.to_string(),
            baseline,
            files: Some(FileMount {
                root: root.clone(),
                rules: target.rules,
                off_limits: target.off_limits.clone(),
                phase: Phase::Stashing,
            }),
            common: match source {
                FileSource::Common { key, .. } => Some(key.to_string()),
                _ => None,
            },
        };
        self.write_mount(&active)?;
        let stash = self.paths.guest_saves_dir();
        let placed = (|| {
            // Left by a mount whose record was lost.
            self.remove_links(&root, &matcher, &target.off_limits)?;
            for rel in save_files::scan(&root, &matcher, &target.off_limits)? {
                save_files::move_file(&root, &stash, &rel)?;
            }
            self.set_phase(&mut active, Phase::Filling)?;
            if let Some(dir) = &dir {
                for rel in active.baseline.keys() {
                    match source {
                        FileSource::Own => save_files::link_file(dir, &root, rel)?,
                        _ => save_files::copy_file(dir, &root, rel)?,
                    }
                }
            }
            self.set_phase(&mut active, Phase::Mounted)
        })();
        if let Err(e) = placed {
            self.put_station_files_back(&mut active);
            return Err(e);
        }
        *lock_or_recover(&self.active) = Some(active);
        Ok(())
    }

    /// Records that the files are in place for `phase`. They have to be on
    /// disk before that is: btrfs keeps a record that was flushed and may
    /// lose the renames before it, and files would be taken for others.
    fn set_phase(&self, active: &mut ActiveSave, phase: Phase) -> Result<(), String> {
        if let Some(mount) = active.files.as_mut() {
            syncfs(&mount.root);
            syncfs(&self.paths.dir);
            mount.phase = phase;
        }
        self.write_mount(active)
    }

    /// Takes the links to players' files out of a save folder; the files stay.
    fn remove_links(
        &self,
        root: &Path,
        matcher: &Matcher,
        off_limits: &OffLimits,
    ) -> Result<(), String> {
        for rel in save_files::links_into(root, matcher, off_limits, &self.paths.players_dir())? {
            let path = root.join(&rel);
            std::fs::remove_file(&path).map_err(io_err("cannot remove", &path))?;
        }
        Ok(())
    }

    /// Station files in the stash that have no place to go back to: kept for
    /// the operator.
    fn set_stash_aside(&self, why: &str) -> Result<(), String> {
        let stash = self.paths.guest_saves_dir();
        if save_files::list_tree(&stash).is_ok_and(|files| files.is_empty()) {
            return Ok(());
        }
        let aside = stash.with_file_name(format!("guest-saves.lost-{}", uuid::Uuid::new_v4()));
        std::fs::rename(&stash, &aside).map_err(io_err("cannot move", &stash))?;
        log::error!(
            "remote: found save files of this station {why} - kept in {}",
            aside.display()
        );
        Ok(())
    }

    /// Whether the station's files can go back into the save folder `root` of
    /// `game`, which is made for them if need be. Not when a file has its name
    /// by now, and not when its package is gone: the folder would pass for a
    /// game installed by hand.
    fn takes_files_back(&self, game: &str, root: &Path) -> bool {
        match std::fs::metadata(root) {
            Ok(m) => m.is_dir(),
            Err(e) if e.kind() == std::io::ErrorKind::NotADirectory => false,
            Err(_) => {
                let package = package_dir(&self.paths, game);
                !root.starts_with(&package) || package.is_dir()
            }
        }
    }

    /// Takes the player's files out again without keeping anything: the game
    /// never ran on them. On failure the record stays for [`Saves::settle`].
    fn put_station_files_back(&self, active: &mut ActiveSave) {
        let started = active
            .files
            .as_ref()
            .is_some_and(|m| m.phase == Phase::Mounted);
        let undone = if started {
            self.set_phase(active, Phase::Clearing)
        } else {
            Ok(())
        }
        .and_then(|()| self.unmount_files(active, false));
        match undone {
            Ok(_) => self.clear_mount(),
            Err(e) => log::error!("remote: cannot put the station's save files back: {e}"),
        }
    }

    /// Ends a save-files mount from whatever phase it is in: collects the
    /// player's progress if the game ran, removes the player's files and
    /// moves the station's back. Safe to repeat. `true` when a new version of
    /// the player's save was queued. Call with `lock` held.
    fn unmount_files(&self, active: &mut ActiveSave, recovered: bool) -> Result<bool, String> {
        let Some(mount) = active.files.clone() else {
            return Ok(false);
        };
        let mut saved = false;
        let matcher = Matcher::parse(&mount.rules)?;
        // A game may delete its own save folder, and it goes with the package.
        // That is no empty save: the copy stays as it is.
        let there = match std::fs::metadata(&mount.root) {
            Ok(m) => m.is_dir(),
            Err(e) => !matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ),
        };
        let mut phase = mount.phase;
        if phase == Phase::Mounted {
            if !there {
                log::warn!(
                    "remote: '{}' has no save folder any more ({}) - nothing to collect",
                    active.game,
                    mount.root.display()
                );
            } else if let Some(key) = active.common.clone() {
                self.collect_common(active, &key, &mount, &matcher, recovered)?;
            } else if !active.player_id.is_empty() {
                saved = self.collect_files(active, &mount, &matcher, recovered)?;
            }
            phase = Phase::Clearing;
            self.set_phase(active, phase)?;
        }
        if matches!(phase, Phase::Filling | Phase::Clearing) {
            if there {
                self.remove_links(&mount.root, &matcher, &mount.off_limits)?;
                for rel in save_files::scan(&mount.root, &matcher, &mount.off_limits)? {
                    let path = mount.root.join(&rel);
                    std::fs::remove_file(&path).map_err(io_err("cannot remove", &path))?;
                }
            }
            self.set_phase(active, Phase::Returning)?;
        }
        if !self.takes_files_back(&active.game, &mount.root) {
            let why = format!("whose place is gone ({})", mount.root.display());
            self.set_stash_aside(&why)?;
            return Ok(saved);
        }
        let stash = self.paths.guest_saves_dir();
        for rel in save_files::list_tree(&stash)? {
            save_files::move_file(&stash, &mount.root, &rel)?;
        }
        syncfs(&mount.root);
        remove_dir_all_if_exists(&stash).map_err(io_err("cannot clear", &stash))?;
        Ok(saved)
    }

    /// Queues what the game left in its save folder as the player's newest
    /// save, when it changed (`true`). Call with `lock` held.
    ///
    /// Links become files of their own first: from then on the save folder
    /// holds everything, whatever happens to the station's copy, so this can
    /// be cut off at any point and repeated. (A link may also have another
    /// name by now: games rotate backups.)
    fn collect_files(
        &self,
        active: &ActiveSave,
        mount: &FileMount,
        matcher: &Matcher,
        recovered: bool,
    ) -> Result<bool, String> {
        let players = self.paths.players_dir();
        for rel in save_files::links_into(&mount.root, matcher, &mount.off_limits, &players)? {
            if matcher.matches(&rel) {
                save_files::detach_link(&mount.root, &rel)?;
            }
        }
        let files = collectable(&active.game, mount, matcher)?;
        let dir = self.slot_dir(&active.player_id, &active.game, active.slot);
        let mut total = 0;
        let mut largest = 0;
        for rel in &files {
            let path = mount.root.join(rel);
            let size = std::fs::metadata(&path)
                .map_err(io_err("cannot read", &path))?
                .len();
            total += size;
            largest = size.max(largest);
        }
        if files.len() > MAX_TREE_FILES || total > MAX_TREE_BYTES || largest > MAX_UPLOAD_BYTES {
            // Never a part of it: the next sync would delete the rest.
            log::error!(
                "remote: the save of '{}' is too large to keep ({} files, {} MiB; at most \
                 {MAX_TREE_FILES} files, {} MiB in all and {} MiB each) - make its save rules \
                 narrower. The player's progress of this session is lost",
                active.game,
                files.len(),
                total / (1024 * 1024),
                MAX_TREE_BYTES / (1024 * 1024),
                MAX_UPLOAD_BYTES / (1024 * 1024),
            );
            // What the game wrote through the links is a part of it too: the
            // next launch gets the last complete save from the platform.
            let intact = snapshot_tree(&dir).is_ok_and(|now| {
                let mut linked = active.baseline.iter();
                linked.all(|(rel, file)| now.get(rel) == Some(file))
            });
            if !intact {
                remove_whole(&dir).map_err(io_err("cannot clear", &dir))?;
                self.forget_known(&active.player_id, &active.game, active.slot);
            }
            return Ok(false);
        }
        let incoming = dir.with_file_name(format!(
            ".{}.incoming-{}",
            active.slot,
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&incoming).map_err(io_err("cannot create", &incoming))?;
        let collected = (|| -> Result<bool, String> {
            for rel in &files {
                save_files::copy_file(&mount.root, &incoming, rel)?;
            }
            // Hashed from the copy: a game still writing can't change it.
            let after = snapshot_tree(&incoming).map_err(io_err("cannot read", &incoming))?;
            if after == active.baseline {
                return Ok(false);
            }
            discard(&replace(&dir, &incoming, || Ok(()))?);
            let mut state = self.load_state(&active.player_id);
            self.queue_upload(
                &mut state,
                &active.player_id,
                &active.session_id,
                &active.game,
                active.slot,
                FILES_KIND,
                &dir,
                &after,
                false,
            )?;
            Ok(true)
        })();
        if !matches!(collected, Ok(true)) {
            discard(&incoming);
        }
        let queued = collected?;
        match queued {
            true if recovered => log::warn!(
                "remote: the save of '{}' was still in use when the launcher stopped - it is \
                 queued for upload",
                active.game
            ),
            true => log::info!("remote: the save of '{}' is queued for upload", active.game),
            false => log::info!("remote: the save of '{}' didn't change", active.game),
        }
        Ok(queued)
    }

    /// Finishes a save-files mount that couldn't be taken back when its game
    /// ended, so nobody plays on another player's files.
    pub fn settle(&self) -> Result<(), String> {
        let _guard = lock_or_recover(&self.lock);
        if lock_or_recover(&self.active).is_some() {
            return Ok(());
        }
        let Ok(Some(mut active)) = read_json::<ActiveSave>(&self.paths.mounted_save()) else {
            return Ok(());
        };
        if active.files.is_none() {
            return Ok(());
        }
        self.unmount_files(&mut active, true)?;
        self.clear_mount();
        Ok(())
    }

    /// Before a launch of `game`, which saves into `folders`: [`Self::settle`].
    /// When that fails, only a launch that would come across those files is
    /// refused: one folder nobody can tidy up must not stop the whole station.
    pub fn settle_for(&self, game: &str, folders: &[PathBuf]) -> Result<(), String> {
        let Err(e) = self.settle() else {
            return Ok(());
        };
        log::error!("remote: the save files of the last game are still in place: {e}");
        let Some((left, root)) = self.left_in_place() else {
            return Ok(());
        };
        let shared = folders.iter().any(|folder| {
            let folder = folder.canonicalize().unwrap_or_else(|_| folder.clone());
            folder.starts_with(&root) || root.starts_with(&folder)
        });
        if left == game || shared {
            return Err(e);
        }
        Ok(())
    }

    /// The game whose save files couldn't be taken back, and where they are.
    fn left_in_place(&self) -> Option<(String, PathBuf)> {
        let active: ActiveSave = read_json(&self.paths.mounted_save()).ok().flatten()?;
        Some((active.game, active.files?.root))
    }

    /// There is one record of a mount and one stash: while they are needed to
    /// take files back, no other save is put in place. Call with `lock` held.
    fn check_nothing_left(&self) -> Result<(), String> {
        match self.left_in_place() {
            Some((game, _)) => Err(format!("the save files of '{game}' are still in place")),
            None => Ok(()),
        }
    }

    /// The launch that [`Saves::prepare`] or [`Saves::prepare_files`] was
    /// for didn't happen.
    pub fn abort(&self) {
        let _guard = lock_or_recover(&self.lock);
        let Some(mut active) = lock_or_recover(&self.active).take() else {
            return;
        };
        if active.files.is_some() {
            self.put_station_files_back(&mut active);
        } else {
            self.clear_mount();
        }
    }

    /// The session of `game` ended: queue the slot's cards for upload when
    /// they changed. (The emulator gets its own folder back from
    /// [`crate::memory_cards::on_session_end`].)
    ///
    /// Answers whose save, and which slot, has something new in it.
    pub fn finish(&self, game: &str) -> Option<SavedSlot> {
        // The lock before the slot is released: a sync must find it either
        // mounted or queued, never in between.
        let _guard = lock_or_recover(&self.lock);
        let active = {
            let mut slot = lock_or_recover(&self.active);
            match slot.as_ref() {
                Some(a) if a.game == game => slot.take(),
                _ => None,
            }
        };
        let mut active = active?;
        let saved = if active.files.is_some() {
            self.unmount_files(&mut active, false)
                .map_err(|e| log::error!("remote: cannot collect the save of '{game}': {e}"))
        } else {
            self.queue_changes(&active, false)
        };
        // On failure the mount record stays: the next start tries again.
        let saved = saved.ok()?;
        self.clear_mount();
        saved.then_some(SavedSlot {
            player_id: active.player_id,
            slot: active.slot,
        })
    }

    /// Queues the cards of `active`'s slot when they changed since it was
    /// mounted (`true`). Call with `lock` held.
    fn queue_changes(&self, active: &ActiveSave, recovered: bool) -> Result<bool, ()> {
        let dir = self.slot_dir(&active.player_id, &active.game, active.slot);
        let after = snapshot(&dir).map_err(|e| {
            log::warn!("remote: cannot read {}: {e}", dir.display());
        })?;
        if after == active.baseline {
            return Ok(false);
        }
        let mut state = self.load_state(&active.player_id);
        self.queue_upload(
            &mut state,
            &active.player_id,
            &active.session_id,
            &active.game,
            active.slot,
            &active.emulator,
            &dir,
            &after,
            false,
        )
        .map_err(|e| log::warn!("remote: {e}"))?;
        if recovered {
            log::warn!(
                "remote: save {} of '{}' was still in use when the launcher stopped - \
                 its cards are queued for upload",
                active.slot,
                active.game
            );
        } else {
            log::info!(
                "remote: save {} of '{}' queued for upload",
                active.slot,
                active.game
            );
        }
        Ok(true)
    }

    /// At startup, before anything else touches the players' folders: a
    /// slot still recorded as mounted belongs to a game that never finished
    /// (crash, restart, power cut). Its changed cards are queued now rather
    /// than at the player's next sign-in, which may never come; the emulator
    /// gets its own memory-card folder back.
    pub fn recover(&self) {
        self.remove_stale_downloads();
        let path = self.paths.mounted_save();
        let mut active: ActiveSave = match read_json(&path) {
            Ok(Some(a)) => a,
            Ok(None) => return,
            Err(e) => {
                // The sync still won't download over the slot's changes.
                log::warn!("remote: {e} - ignored");
                self.clear_mount();
                return;
            }
        };
        if let Some(emulator) = Emulator::parse(&active.emulator) {
            if let Err(e) = self.cards.mount(emulator, None) {
                log::warn!("cannot restore the emulator's memory-card folder: {e}");
            }
        }
        // Save files nobody owns (a preset, a guest's new game, a common
        // save) have no player.
        let ownerless = active.files.is_some() && active.player_id.is_empty();
        if !(ownerless || is_valid_player_id(&active.player_id))
            || !crate::games::is_valid_game_id(&active.game)
            || !is_valid_slot(active.slot)
            || active
                .common
                .as_deref()
                .is_some_and(|k| !is_valid_preset_key(k))
        {
            log::warn!("remote: ignoring an invalid mounted-save record");
            self.clear_mount();
            return;
        }
        let _guard = lock_or_recover(&self.lock);
        if active.files.is_some() {
            match self.unmount_files(&mut active, true) {
                Ok(_) => self.clear_mount(),
                Err(e) => log::error!("remote: cannot take back the save of a player: {e}"),
            }
            return;
        }
        if self.queue_changes(&active, true).is_ok() {
            self.clear_mount();
        }
    }
}

impl Saves {
    /// Download folders a crash left behind (`<game>/.<slot>.incoming-…`,
    /// and the same next to the copies of common saves).
    fn remove_stale_downloads(&self) {
        self.remove_stale_common_downloads();
        let Ok(players) = std::fs::read_dir(self.paths.players_dir()) else {
            return;
        };
        for player in players.flatten() {
            let Ok(games) = std::fs::read_dir(player.path().join("saves")) else {
                continue;
            };
            for game in games.flatten() {
                let Ok(entries) = std::fs::read_dir(game.path()) else {
                    continue;
                };
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if name.starts_with('.') && name.contains(".incoming") {
                        discard(&entry.path());
                    }
                }
            }
        }
    }
}

/// Removes a download folder that won't be used.
fn discard(incoming: &Path) {
    if let Err(e) = remove_dir_all_if_exists(incoming) {
        log::warn!("remote: cannot remove {}: {e}", incoming.display());
    }
}

fn find<'a>(state: &'a PlayerState, game: &str, slot: u8) -> Option<&'a RemoteSave> {
    state
        .saves
        .iter()
        .find(|s| s.game == game && s.slot == u64::from(slot))
}

impl SaveVersions for Saves {
    fn current_version(&self, player_id: &str, game: &str, slot: u8) -> Option<Option<u64>> {
        if !is_valid_player_id(player_id) || !self.state_path(player_id).exists() {
            return None;
        }
        let _guard = lock_or_recover(&self.lock);
        self.load_state(player_id)
            .get(game, slot)
            .map(|s| s.version)
    }

    fn uploaded(&self, player_id: &str, game: &str, version: u64, save: &SaveUpload) {
        if !is_valid_player_id(player_id) || !self.player_dir(player_id).exists() {
            return;
        }
        let _guard = lock_or_recover(&self.lock);
        let mut state = self.load_state(player_id);
        let record = state.entry(game, save.slot);
        record.version = Some(version);
        if !save.archive {
            record.files = Some(by_name(&save.files));
        }
        self.try_store_state(player_id, &state);
    }

    fn common_version(&self, game: &str, preset: &str) -> Option<u64> {
        self.common_record_version(game, preset)
    }

    fn common_uploaded(&self, game: &str, version: u64, save: &CommonSaveUpload) {
        self.common_record_uploaded(game, version, save);
    }

    fn sweep(&self) {
        // Unknown what is still queued: keep everybody's saves.
        let Some(mut keep) = self.uploads.pending_players() else {
            return;
        };
        let _guard = lock_or_recover(&self.lock);
        keep.extend(lock_or_recover(&self.signed_in).clone());
        let mounted = self.mounted();
        keep.extend(mounted.as_ref().map(|a| a.player_id.clone()));
        let Ok(entries) = std::fs::read_dir(self.paths.players_dir()) else {
            return;
        };
        for entry in entries.flatten() {
            let id = entry.file_name().to_string_lossy().into_owned();
            if !is_valid_player_id(&id) {
                continue;
            }
            let left = self.sweep_player(&id, mounted.as_ref());
            if left || keep.contains(&id) {
                continue;
            }
            if let Err(e) = remove_dir_all_if_exists(&entry.path()) {
                log::warn!("remote: cannot remove {}: {e}", entry.path().display());
            }
        }
    }
}

impl Saves {
    /// Asks the platform which of the players this station keeps something of
    /// had their data deleted, and deletes it here too - progress the platform
    /// never got included. `false` when somebody's files are still in use:
    /// then it has to be done again.
    pub fn forget_deleted_players(&self) -> Result<bool, ApiError> {
        let Some(client) = self.client.get() else {
            return Ok(true);
        };
        let mut done = true;
        for asked in self.kept_players().chunks(MAX_ASKED_PLAYERS) {
            let forgotten: HashSet<String> = client
                .forgotten_players(asked)?
                .into_iter()
                .filter(|id| asked.contains(id))
                .collect();
            if !forgotten.is_empty() {
                done &= self.forget_players(&forgotten);
            }
        }
        Ok(done)
    }

    /// The players the station keeps saves of, or has some queued.
    fn kept_players(&self) -> Vec<String> {
        let mut players = self.uploads.pending_players().unwrap_or_default();
        if let Ok(entries) = std::fs::read_dir(self.paths.players_dir()) {
            players.extend(
                entries
                    .flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned()),
            );
        }
        // The platform's ids are UUIDs, and it refuses a list with anything else.
        players.retain(|id| is_valid_player_id(id) && uuid::Uuid::try_parse(id).is_ok());
        players.into_iter().collect()
    }

    /// Deletes everything kept of `players`; `false` when one of them is
    /// signed in or being played as, whose files have to stay for now.
    fn forget_players(&self, players: &HashSet<String>) -> bool {
        let _guard = lock_or_recover(&self.lock);
        let mut in_use: HashSet<String> =
            lock_or_recover(&self.signed_in).iter().cloned().collect();
        in_use.extend(self.mounted().map(|a| a.player_id));
        let gone: HashSet<String> = players.difference(&in_use).cloned().collect();
        self.uploads.forget_players(&gone);
        lock_or_recover(&self.known).retain(|(player, ..)| !gone.contains(player));
        let mut done = gone.len() == players.len();
        for id in &gone {
            let dir = self.player_dir(id);
            match remove_dir_all_if_exists(&dir) {
                Ok(()) => log::info!("remote: forgot player {id}, whose data was deleted"),
                Err(e) => {
                    log::warn!("remote: cannot remove {}: {e}", dir.display());
                    done = false;
                }
            }
        }
        done
    }

    /// The save in place for a game: running, or ended without its progress
    /// queued yet. Call with `lock` held.
    fn mounted(&self) -> Option<ActiveSave> {
        lock_or_recover(&self.active).clone().or_else(|| {
            read_json::<ActiveSave>(&self.paths.mounted_save())
                .ok()
                .flatten()
        })
    }

    /// Deletes the copies of the player's saves nobody used for
    /// [`KEEP_UNUSED`]; whether anything worth keeping is left. Call with
    /// `lock` held.
    fn sweep_player(&self, id: &str, mounted: Option<&ActiveSave>) -> bool {
        let mut state = self.load_state(id);
        let before = state.clone();
        for (game, slots) in &mut state.games {
            slots.retain(|slot, record| {
                // The month of a copy of an older launcher starts now.
                let used_at = *record.used_at.get_or_insert_with(unix_now);
                let mounted = mounted
                    .is_some_and(|a| a.player_id == id && a.game == *game && a.slot == *slot);
                if unix_now().saturating_sub(used_at) < KEEP_UNUSED.as_secs()
                    || mounted
                    || self.in_use(id, game, *slot)
                {
                    return true;
                }
                let dir = self.slot_dir(id, game, *slot);
                let kind = lock_or_recover(&self.personal_games)
                    .get(game)
                    .copied()
                    .unwrap_or(SaveKind::Files);
                let uploaded = kind.snapshot(&dir).is_ok_and(|now| {
                    now.is_empty() || record.files.as_ref().is_none_or(|f| *f == hashes(&now))
                });
                if !uploaded {
                    log::warn!(
                        "remote: keeping an unused save of '{game}': the platform never got \
                         what is in {}",
                        dir.display()
                    );
                    return true;
                }
                match remove_whole(&dir) {
                    Ok(()) => {
                        log::info!("remote: deleted an unused copy of a save of '{game}'");
                        false
                    }
                    Err(e) => {
                        log::warn!("remote: cannot remove {}: {e}", dir.display());
                        true
                    }
                }
            });
        }
        state.games.retain(|_, slots| !slots.is_empty());
        if state.games != before.games {
            self.try_store_state(id, &state);
        }
        if !state.games.is_empty() {
            return true;
        }
        // Files without any record (it was lost): the folder's own age counts.
        let dir = self.player_dir(id);
        let has_files = save_files::list_tree(&dir.join("saves")).map_or(true, |f| !f.is_empty());
        has_files
            && std::fs::metadata(dir.join("saves"))
                .and_then(|m| m.modified())
                .is_ok_and(|t| t.elapsed().unwrap_or_default() < KEEP_UNUSED)
    }
}

/// The files of a session's save. Whatever the rules name besides them is
/// nobody's progress and stays where it is, so say so.
fn collectable(game: &str, mount: &FileMount, matcher: &Matcher) -> Result<Vec<String>, String> {
    let (files, left_out) = save_files::scan_all(&mount.root, matcher, &mount.off_limits)?;
    if !left_out.is_empty() {
        let first: Vec<&String> = left_out.iter().take(5).collect();
        log::warn!(
            "remote: {} file(s) can't be part of a save of '{game}' and are not kept - links, or \
             names the platform doesn't take: {first:?}",
            left_out.len()
        );
    }
    Ok(files)
}

/// Downloads one file of a save (sha256, destination).
type Download<'a> = &'a dyn Fn(&str, &Path) -> Result<(), ApiError>;

/// Downloads the `files` of a save that differ from `local` (the files in
/// `dir`) into a fresh folder next to `dir`, which isn't touched.
fn fetch(
    dir: &Path,
    files: &[SaveFile],
    local: &Snapshot,
    kind: SaveKind,
    download: Download<'_>,
) -> Result<PathBuf, String> {
    if files.len() > kind.max_files() {
        return Err(format!("the save has {} files", files.len()));
    }
    for f in files {
        if !kind.accepts(&f.name) || !is_valid_sha256(&f.sha256) {
            return Err(format!("the save has an invalid file entry '{}'", f.name));
        }
    }
    let incoming = match (dir.parent(), dir.file_name()) {
        (Some(parent), Some(name)) => parent.join(format!(
            ".{}.incoming-{}",
            name.to_string_lossy(),
            uuid::Uuid::new_v4()
        )),
        _ => return Err(format!("{} is not a save folder", dir.display())),
    };
    std::fs::create_dir_all(&incoming).map_err(io_err("cannot create", &incoming))?;
    let fetched = (|| {
        for f in files {
            if local.get(&f.name).is_some_and(|(sha, _)| sha == &f.sha256) {
                continue;
            }
            let target = incoming.join(&f.name);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(io_err("cannot create", parent))?;
            }
            download(&f.sha256, &target).map_err(|e| format!("{}: {e}", f.name))?;
            let got = sha256_file(&target).map_err(io_err("cannot read", &target))?;
            if got != f.sha256 {
                return Err(format!("{} failed its SHA-256 check", f.name));
            }
        }
        Ok(())
    })();
    match fetched {
        Ok(()) => Ok(incoming),
        Err(e) => {
            discard(&incoming);
            Err(e)
        }
    }
}

/// Where a save's folder goes before it is deleted. Named like a download, so
/// that one left behind is cleaned up.
fn aside(dir: &Path) -> PathBuf {
    let name = dir.file_name().unwrap_or_default().to_string_lossy();
    dir.with_file_name(format!(".{name}.incoming-old-{}", uuid::Uuid::new_v4()))
}

/// Deletes a save's folder. Cut off halfway, no part of it is left there,
/// which would pass for progress.
fn remove_whole(dir: &Path) -> std::io::Result<()> {
    let old = aside(dir);
    match std::fs::rename(dir, &old) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        moved => moved?,
    }
    discard(&old);
    Ok(())
}

/// Puts the folder `incoming` in the place of `dir`, as a whole. In between,
/// `dir` isn't there and `record` runs; when that fails, nothing changes.
/// Returns where the old folder is now, for the caller to discard.
fn replace(
    dir: &Path,
    incoming: &Path,
    record: impl FnOnce() -> Result<(), String>,
) -> Result<PathBuf, String> {
    let old = aside(dir);
    let moved = match std::fs::rename(dir, &old) {
        Ok(()) => true,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => return Err(io_err("cannot move", dir)(e)),
    };
    if let Err(e) = record() {
        if moved {
            if let Err(e) = std::fs::rename(&old, dir) {
                log::error!("remote: cannot put {} back: {e}", dir.display());
            }
        }
        return Err(e);
    }
    std::fs::rename(incoming, dir).map_err(io_err("cannot move", incoming))?;
    Ok(old)
}

/// Makes `dir` (holding `local`) hold `files`: the ones that changed were
/// fetched into `incoming`, the others are still the same. `record` writes
/// down that it does.
///
/// Whenever this is cut off, `dir` is the old version, or the new one with
/// its record, or not there, which is never taken for progress. Anything
/// else would be uploaded over the player's newest save.
fn commit(
    dir: &Path,
    incoming: &Path,
    files: &[SaveFile],
    local: &Snapshot,
    record: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    for f in files {
        if local.get(&f.name).is_some_and(|(sha, _)| sha == &f.sha256) {
            save_files::share_file(dir, incoming, &f.name)?;
        }
    }
    let old = replace(dir, incoming, || {
        syncfs(incoming);
        record()
    })?;
    // What was next to the save and no part of it: a card kept as a folder.
    for entry in std::fs::read_dir(&old).into_iter().flatten().flatten() {
        let (name, to) = (entry.file_name(), dir.join(entry.file_name()));
        if !local.keys().any(|rel| Path::new(rel).starts_with(&name)) && !to.exists() {
            if let Err(e) = std::fs::rename(entry.path(), &to) {
                log::warn!("remote: cannot keep {}: {e}", to.display());
            }
        }
    }
    discard(&old);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshots_detect_changes_and_ignore_non_card_files() {
        let dir = tempfile::TempDir::new().unwrap();
        let d = dir.path();
        assert!(snapshot(&d.join("missing")).unwrap().is_empty());
        std::fs::write(d.join("Mcd001.ps2"), b"one").unwrap();
        std::fs::write(d.join(".hidden"), b"x").unwrap();
        std::fs::create_dir(d.join("folder-card")).unwrap();
        let before = snapshot(d).unwrap();
        assert_eq!(before.keys().collect::<Vec<_>>(), ["Mcd001.ps2"]);
        assert_eq!(before["Mcd001.ps2"].1, 3);

        assert_eq!(snapshot(d).unwrap(), before, "unchanged");
        std::fs::write(d.join("Mcd001.ps2"), b"two").unwrap();
        assert_ne!(snapshot(d).unwrap(), before, "content changed");
        std::fs::write(d.join("Mcd001.ps2"), b"one").unwrap();
        std::fs::write(d.join("Mcd002.ps2"), b"new").unwrap();
        assert_ne!(snapshot(d).unwrap(), before, "file added");

        // Never a partial save.
        for i in 3..=MAX_FILES + 1 {
            std::fs::write(d.join(format!("Mcd{i:03}.ps2")), b"x").unwrap();
        }
        assert!(snapshot(d).is_err());
    }

    // A folder that is neither the old version nor the recorded one would
    // pass for progress and replace the player's newest save.
    #[test]
    fn a_downloaded_version_takes_the_place_of_the_old_one_as_a_whole() {
        let tmp = tempfile::TempDir::new().unwrap();
        let (dir, incoming) = (tmp.path().join("1"), tmp.path().join(".1.incoming-x"));
        let write = |root: &Path, files: &[(&str, &str)]| {
            for (name, data) in files {
                let file = root.join(name);
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                std::fs::write(file, data).unwrap();
            }
        };
        let old = [("gone", "3"), ("profile", "3"), ("world", "same")];
        let new = [("a", "4"), ("profile/ada", "4"), ("world", "same")];
        write(&dir, &old);
        let local = snapshot_tree(&dir).unwrap();
        write(&incoming, &new);
        let version = snapshot_tree(&incoming).unwrap();
        let files: Vec<SaveFile> = version
            .iter()
            .map(|(name, (sha256, size))| SaveFile {
                name: name.clone(),
                sha256: sha256.clone(),
                size: *size,
            })
            .collect();
        // Only what changed is downloaded.
        std::fs::remove_file(incoming.join("world")).unwrap();

        let full = || {
            assert!(!dir.exists(), "never progress, whatever the record says");
            Err("the disk is full".to_string())
        };
        commit(&dir, &incoming, &files, &local, full).unwrap_err();
        assert_eq!(snapshot_tree(&dir).unwrap(), local);

        commit(&dir, &incoming, &files, &local, || Ok(())).unwrap();
        assert_eq!(snapshot_tree(&dir).unwrap(), version);
        assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 1);
    }

    // PCSX2 can keep a card as a folder, which is never uploaded.
    #[test]
    fn a_download_keeps_what_is_no_part_of_the_save() {
        let tmp = tempfile::TempDir::new().unwrap();
        let (dir, incoming) = (tmp.path().join("1"), tmp.path().join(".1.incoming-x"));
        std::fs::create_dir_all(dir.join("Mcd003.ps2")).unwrap();
        std::fs::write(dir.join("Mcd003.ps2/save"), "folder card").unwrap();
        std::fs::write(dir.join("Mcd001.ps2"), "3").unwrap();
        let local = snapshot(&dir).unwrap();
        std::fs::create_dir(&incoming).unwrap();
        std::fs::write(incoming.join("Mcd002.ps2"), "4").unwrap();
        let files = [SaveFile {
            name: "Mcd002.ps2".into(),
            sha256: sha256_file(&incoming.join("Mcd002.ps2")).unwrap(),
            size: 1,
        }];
        commit(&dir, &incoming, &files, &local, || Ok(())).unwrap();
        assert_eq!(
            save_files::list_tree(&dir).unwrap(),
            ["Mcd002.ps2", "Mcd003.ps2/save"]
        );
    }

    #[test]
    fn player_ids_and_slots_cannot_escape_their_folder() {
        assert!(is_valid_player_id("7c0e2b9a-1d2f-4c5e-9a0b-1c2d3e4f5a6b"));
        for bad in ["", "..", "a/b", "a b"] {
            assert!(!is_valid_player_id(bad), "{bad}");
        }
        assert!(!is_valid_slot(0));
        assert!(is_valid_slot(1) && is_valid_slot(3));
        assert!(!is_valid_slot(4));
    }

    #[test]
    fn local_state_keeps_one_record_per_slot() {
        let mut state = LocalState::default();
        state.set("ico", 1, Some(4), BTreeMap::new());
        state.set("ico", 3, None, BTreeMap::new());
        let json = serde_json::to_value(&state).unwrap();
        assert_eq!(json["games"]["ico"]["1"]["version"], 4);
        let back: LocalState = serde_json::from_value(json).unwrap();
        assert_eq!(back.get("ico", 1).unwrap().version, Some(4));
        assert_eq!(back.get("ico", 3).unwrap().version, None);
        assert!(back.get("ico", 2).is_none());
    }

    fn remote(version: u64, files: &[(&str, &str)]) -> RemoteSave {
        serde_json::from_value(serde_json::json!({
            "game": "ico", "slot": 1, "emulator": "pcsx2", "version": version,
            "files": files.iter().map(|(n, sha)| serde_json::json!({
                "name": n, "sha256": sha, "size": 1,
            })).collect::<Vec<_>>(),
        }))
        .unwrap()
    }

    fn files(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
        entries
            .iter()
            .map(|(n, sha)| (n.to_string(), sha.to_string()))
            .collect()
    }

    fn record(version: Option<u64>, synced: Option<&[(&str, &str)]>) -> LocalSave {
        LocalSave {
            version,
            files: synced.map(files),
            used_at: None,
        }
    }

    #[test]
    fn a_sync_never_overwrites_cards_the_platform_never_got() {
        let v3 = remote(3, &[("Mcd001.ps2", "a")]);
        let v4 = remote(4, &[("Mcd001.ps2", "b")]);
        let at_v3 = record(Some(3), Some(&[("Mcd001.ps2", "a")]));
        let played = files(&[("Mcd001.ps2", "p")]);
        let as_v3 = files(&[("Mcd001.ps2", "a")]);

        // In step.
        assert_eq!(plan_sync(Some(&at_v3), &as_v3, Some(&v3)), Plan::UpToDate);
        assert_eq!(plan_sync(None, &BTreeMap::new(), None), Plan::UpToDate);
        // Played elsewhere: the platform is newer, the folder untouched.
        assert_eq!(plan_sync(Some(&at_v3), &as_v3, Some(&v4)), Plan::Download);
        // Deleted on the website.
        assert_eq!(plan_sync(Some(&at_v3), &as_v3, None), Plan::Clear);
        // An empty folder is never "progress".
        assert_eq!(
            plan_sync(Some(&at_v3), &BTreeMap::new(), Some(&v3)),
            Plan::Download
        );

        // Played here and never uploaded: whatever the platform has.
        assert_eq!(plan_sync(Some(&at_v3), &played, Some(&v3)), Plan::Upload);
        assert_eq!(plan_sync(Some(&at_v3), &played, Some(&v4)), Plan::Upload);
        assert_eq!(plan_sync(Some(&at_v3), &played, None), Plan::Upload);
        let empty = record(None, Some(&[]));
        assert_eq!(plan_sync(Some(&empty), &played, None), Plan::Upload);
        // The record itself was lost.
        assert_eq!(plan_sync(None, &played, Some(&v3)), Plan::Upload);
    }

    #[test]
    fn records_of_older_launchers_only_know_the_version() {
        let v3 = remote(3, &[("Mcd001.ps2", "a")]);
        let v4 = remote(4, &[("Mcd001.ps2", "b")]);
        let old = record(Some(3), None);
        let played = files(&[("Mcd001.ps2", "p")]);
        // Same version, other files: changed here.
        assert_eq!(plan_sync(Some(&old), &played, Some(&v3)), Plan::Upload);
        // A newer version: no way to tell - kept in the history, then the
        // platform's copy is loaded.
        assert_eq!(plan_sync(Some(&old), &played, Some(&v4)), Plan::Archive);
        // Deleted on the website: as before.
        assert_eq!(plan_sync(Some(&old), &played, None), Plan::Clear);
        let empty = record(None, None);
        assert_eq!(plan_sync(Some(&empty), &played, None), Plan::Upload);
    }

    #[test]
    fn older_records_still_load() {
        let state: LocalState =
            serde_json::from_str(r#"{"games":{"ico":{"1":{"version":3}}}}"#).unwrap();
        assert_eq!(state.get("ico", 1), Some(&record(Some(3), None)));
    }

    #[test]
    fn remote_saves_are_found_by_game_and_slot() {
        let state: PlayerState = serde_json::from_value(serde_json::json!({
            "sessionId": "s",
            "player": { "id": "u1", "name": "Ada", "image": null },
            "saves": [
                { "game": "ico", "slot": 2, "emulator": "pcsx2", "version": 1, "files": [] },
                { "game": "ico", "slot": 1, "emulator": "pcsx2", "version": 7, "files": [] }
            ]
        }))
        .unwrap();
        assert_eq!(find(&state, "ico", 1).unwrap().version, 7);
        assert_eq!(find(&state, "ico", 2).unwrap().version, 1);
        assert!(find(&state, "ico", 3).is_none());
        assert!(find(&state, "other", 1).is_none());
    }
}
