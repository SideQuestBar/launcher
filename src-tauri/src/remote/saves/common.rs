// SPDX-License-Identifier: GPL-3.0-or-later
//! Common saves: a launch option with `preset` and `keepProgress` plays on
//! the game's common save of that preset - one per game and preset, the same
//! on every station, for guests and signed-in players alike, and nobody's
//! (`docs/station-protocol.md` in the web repo, "Common saves").
//!
//! The station keeps a copy of the newest version it knows in
//! `<appdata>/remote/common-saves/<game>/<preset>/save/` ([`encode_preset`]),
//! next to `state.json` ([`CommonRecord`]): the platform version the copy is
//! based on and its files when it was last in step with the platform. No
//! copy means: start from the preset in the package.
//!
//! Before every launch the platform is asked for the current version
//! ([`Saves::ensure_common`]) and the copy brought in step - unless a version
//! is still waiting to upload: the copy is then the newest one. When the
//! platform can't be asked the launch goes ahead on the copy (or the
//! package's preset), never refused: what is uploaded afterwards still wins,
//! and the platform keeps the version it replaces. Without remote management
//! the copy never leaves the station.
//!
//! The copy is placed and collected through the same phases as a player's
//! save files ([`super::Phase`], [`super::ActiveSave::common`]), so a crash
//! or power cut mid-game is collected by [`Saves::recover`] like theirs.

use super::{
    commit, discard, fetch, hashes, io_err, now_iso, read_json, remove_dir_all_if_exists,
    snapshot_tree, write_json_atomic, ActiveSave, FileMount, Matcher, SaveFile, SaveKind, Saves,
    Snapshot, MAX_TREE_BYTES, MAX_TREE_FILES, MAX_UPLOAD_BYTES,
};
use crate::remote::model::is_valid_sha256;
use crate::remote::uploads::CommonSaveUpload;
use crate::save_files;
use crate::util::lock_or_recover;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The copy's folder inside the preset's folder.
const COPY_DIR: &str = "save";
const STATE_FILE: &str = "state.json";
/// Longer preset keys are named by their hash on disk.
const MAX_ENCODED_LEN: usize = 120;
const MAX_KEY_LEN: usize = 1024;

/// A preset key as the platform names it ([`crate::games::preset_key`]):
/// already normalised, so one preset never has two copies.
pub fn is_valid_preset_key(key: &str) -> bool {
    key.len() <= MAX_KEY_LEN
        && !key.chars().any(|c| c.is_control())
        && crate::games::preset_key(key).as_deref() == Some(key)
}

/// The folder name of a preset's copy: every byte but ASCII letters, digits,
/// `-` and `_` percent-encoded - so no `/`, no `.` (never `..` or hidden) -
/// or `~` and the key's SHA-256 when that is too long (`~` is never left
/// as it is, so the two can't meet).
pub fn encode_preset(key: &str) -> String {
    let mut out = String::with_capacity(key.len());
    for b in key.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    if out.len() <= MAX_ENCODED_LEN {
        return out;
    }
    use sha2::{Digest, Sha256};
    format!(
        "~{}",
        crate::remote::model::to_hex(&Sha256::digest(key.as_bytes()))
    )
}

/// `state.json` of a common save's copy.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CommonRecord {
    /// The platform version the copy is based on; 0 = the package's preset.
    #[serde(default)]
    pub version: u64,
    /// name → sha256 of the copy when it was last in step with the platform
    /// (downloaded, or queued for upload); `None`: there was no copy then
    /// (the package's preset). Anything else in the copy is progress the
    /// platform never got.
    #[serde(default)]
    pub files: Option<BTreeMap<String, String>>,
}

/// What bringing a copy in step with the platform does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CommonPlan {
    /// The copy is the platform's current version.
    UpToDate,
    /// The platform's is the package's preset (never saved, or reset): no copy.
    Clear,
    Download,
    /// The copy holds progress the platform never got (played without
    /// remote management, or its upload was never queued): upload it rather
    /// than replace it.
    Upload,
}

/// Decides from the copy's record, its files (`None`: no copy) and the
/// platform's (`None`: the package's preset).
pub(super) fn plan_common(
    record: &CommonRecord,
    local: Option<&BTreeMap<String, String>>,
    remote: Option<&BTreeMap<String, String>>,
) -> CommonPlan {
    if local == remote {
        return CommonPlan::UpToDate;
    }
    if local.is_some() && local != record.files.as_ref() {
        return CommonPlan::Upload;
    }
    match remote {
        None => CommonPlan::Clear,
        Some(_) => CommonPlan::Download,
    }
}

impl Saves {
    fn common_dir(&self, game: &str, key: &str) -> PathBuf {
        self.paths
            .common_saves_dir()
            .join(game)
            .join(encode_preset(key))
    }

    /// The station's copy of the common save; absent when it starts from the
    /// package's preset.
    pub(super) fn common_copy(&self, game: &str, key: &str) -> PathBuf {
        self.common_dir(game, key).join(COPY_DIR)
    }

    fn common_state_path(&self, game: &str, key: &str) -> PathBuf {
        self.common_dir(game, key).join(STATE_FILE)
    }

    /// Call with `lock` held.
    fn load_common(&self, game: &str, key: &str) -> CommonRecord {
        read_json(&self.common_state_path(game, key))
            .unwrap_or_else(|e| {
                log::warn!("remote: {e} - starting over");
                None
            })
            .unwrap_or_default()
    }

    /// Call with `lock` held.
    fn store_common(&self, game: &str, key: &str, record: &CommonRecord) {
        let path = self.common_state_path(game, key);
        if let Err(e) = write_json_atomic(&path, record) {
            log::warn!("remote: cannot record the common save '{key}' of '{game}': {e}");
        }
    }

    /// The copy's files; `None` when there is no copy. Call with `lock` held.
    fn common_local(&self, game: &str, key: &str) -> Result<Option<Snapshot>, String> {
        let dir = self.common_copy(game, key);
        if !dir.is_dir() {
            return Ok(None);
        }
        snapshot_tree(&dir)
            .map(Some)
            .map_err(|e| format!("{}: {e}", dir.display()))
    }

    /// A version still waiting to upload: the copy is the newest one.
    fn common_pending(&self, game: &str, key: &str) -> bool {
        self.uploads.has_pending_common_save(game, key)
    }

    /// Before a launch on the common save: brings the station's copy in step
    /// with the platform. Never stops the launch.
    pub(super) fn ensure_common(&self, game: &str, key: &str) {
        if let Err(e) = self.sync_common(game, key) {
            let on = if self.common_copy(game, key).is_dir() {
                "this station's copy"
            } else {
                "the package's preset"
            };
            log::warn!(
                "remote: cannot check the common save '{key}' of '{game}' ({e}) - starting on {on}"
            );
        }
    }

    fn sync_common(&self, game: &str, key: &str) -> Result<(), String> {
        let Some(client) = self.client.get() else {
            return Ok(());
        };
        {
            let _guard = lock_or_recover(&self.lock);
            if self.common_pending(game, key) {
                return Ok(());
            }
        }
        let remote = client.common_save(game, key).map_err(|e| e.to_string())?;
        if let Some(files) = &remote.files {
            if files.len() > MAX_TREE_FILES {
                return Err(format!("the common save has {} files", files.len()));
            }
            for f in files {
                if !save_files::is_valid_save_path(&f.name) || !is_valid_sha256(&f.sha256) {
                    return Err(format!(
                        "the common save has an invalid file entry '{}'",
                        f.name
                    ));
                }
            }
        }
        let remote_files: Option<BTreeMap<String, String>> = remote.files.as_ref().map(|files| {
            files
                .iter()
                .map(|f| (f.name.clone(), f.sha256.clone()))
                .collect()
        });
        let dir = self.common_copy(game, key);
        for _ in 0..3 {
            let (local, record) = {
                let _guard = lock_or_recover(&self.lock);
                if self.common_pending(game, key) {
                    return Ok(());
                }
                let mut record = self.load_common(game, key);
                let local = self.common_local(game, key)?;
                let local_hashes = local.as_ref().map(hashes);
                match plan_common(&record, local_hashes.as_ref(), remote_files.as_ref()) {
                    CommonPlan::UpToDate => {
                        record = CommonRecord {
                            version: remote.version,
                            files: local_hashes,
                        };
                        self.store_common(game, key, &record);
                        return Ok(());
                    }
                    CommonPlan::Clear => {
                        remove_dir_all_if_exists(&dir).map_err(io_err("cannot clear", &dir))?;
                        let record = CommonRecord {
                            version: remote.version,
                            files: None,
                        };
                        self.store_common(game, key, &record);
                        return Ok(());
                    }
                    CommonPlan::Upload => {
                        log::warn!(
                            "remote: the common save '{key}' of '{game}' holds progress the \
                             platform never got - uploading it instead of replacing it"
                        );
                        let local = local.unwrap_or_default();
                        self.queue_common(game, key, &dir, &local, &mut record)?;
                        self.store_common(game, key, &record);
                        return Ok(());
                    }
                    CommonPlan::Download => (local, record),
                }
            };
            let files: &[SaveFile] = remote.files.as_deref().unwrap_or_default();
            let have = local.clone().unwrap_or_default();
            let incoming = fetch(&dir, files, &have, SaveKind::Files, &|sha, dest| {
                client.fetch_common_blob(game, sha, dest)
            })?;
            let _guard = lock_or_recover(&self.lock);
            let untouched = !self.common_pending(game, key)
                && self.load_common(game, key) == record
                && self.common_local(game, key).is_ok_and(|now| now == local);
            if !untouched {
                discard(&incoming);
                continue;
            }
            commit(&dir, &incoming, files, &have)?;
            let record = CommonRecord {
                version: remote.version,
                files: remote_files,
            };
            self.store_common(game, key, &record);
            log::info!(
                "remote: loaded version {} of the common save '{key}' of '{game}'",
                remote.version
            );
            return Ok(());
        }
        Err("the common save kept changing during the download".into())
    }

    /// Queues the files in `dir` (`after`) as a new version of the common
    /// save, based on the version the copy is, and records them as in step.
    /// Call with `lock` held.
    fn queue_common(
        &self,
        game: &str,
        key: &str,
        dir: &Path,
        after: &Snapshot,
        record: &mut CommonRecord,
    ) -> Result<(), String> {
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
        let save = CommonSaveUpload {
            id: uuid::Uuid::new_v4().to_string(),
            preset: key.to_string(),
            base_version: record.version,
            saved_at: now_iso(),
            files: Vec::new(),
        };
        self.uploads.enqueue_common_save(game, save, &entries)?;
        record.files = Some(hashes(after));
        Ok(())
    }

    /// Keeps what the game left in its save folder as the common save's new
    /// version, when it changed: the station's copy, queued for upload with
    /// remote management. Call with `lock` held; safe to repeat (copies only).
    pub(super) fn collect_common(
        &self,
        active: &ActiveSave,
        key: &str,
        mount: &FileMount,
        matcher: &Matcher,
        recovered: bool,
    ) -> Result<(), String> {
        let game = &active.game;
        let files = save_files::scan(&mount.root, matcher, &mount.off_limits)?;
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
            log::error!(
                "remote: the common save '{key}' of '{game}' is too large to keep ({} files, {} \
                 MiB; at most {MAX_TREE_FILES} files, {} MiB in all and {} MiB each) - make its \
                 save rules narrower. The progress of this session is lost",
                files.len(),
                total / (1024 * 1024),
                MAX_TREE_BYTES / (1024 * 1024),
                MAX_UPLOAD_BYTES / (1024 * 1024),
            );
            return Ok(());
        }
        let dir = self.common_copy(game, key);
        let parent = self.common_dir(game, key);
        std::fs::create_dir_all(&parent).map_err(io_err("cannot create", &parent))?;
        let incoming = parent.join(format!(".{COPY_DIR}.incoming-{}", uuid::Uuid::new_v4()));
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
            remove_dir_all_if_exists(&dir).map_err(io_err("cannot clear", &dir))?;
            std::fs::rename(&incoming, &dir).map_err(io_err("cannot move", &dir))?;
            let mut record = self.load_common(game, key);
            if self.client.get().is_some() {
                self.queue_common(game, key, &dir, &after, &mut record)?;
            }
            self.store_common(game, key, &record);
            Ok(true)
        })();
        if !matches!(collected, Ok(true)) {
            discard(&incoming);
        }
        let kept = if self.client.get().is_some() {
            "queued for upload"
        } else {
            "kept on this station"
        };
        match collected? {
            true if recovered => log::warn!(
                "remote: the common save '{key}' of '{game}' was still in use when the launcher \
                 stopped - it is {kept}"
            ),
            true => log::info!("remote: the common save '{key}' of '{game}' is {kept}"),
            false => log::info!("remote: the common save '{key}' of '{game}' didn't change"),
        }
        Ok(())
    }

    /// The version the copy is based on, for the uploader; `None` without a
    /// record.
    pub(super) fn common_record_version(&self, game: &str, key: &str) -> Option<u64> {
        if !crate::games::is_valid_game_id(game) || !is_valid_preset_key(key) {
            return None;
        }
        let _guard = lock_or_recover(&self.lock);
        if !self.common_state_path(game, key).exists() {
            return None;
        }
        Some(self.load_common(game, key).version)
    }

    /// The platform stored `version` of the common save.
    pub(super) fn common_record_uploaded(&self, game: &str, key: &str, version: u64) {
        if !crate::games::is_valid_game_id(game) || !is_valid_preset_key(key) {
            return;
        }
        let _guard = lock_or_recover(&self.lock);
        let mut record = self.load_common(game, key);
        record.version = version;
        self.store_common(game, key, &record);
    }

    /// Download and collect folders a crash left behind
    /// (`<game>/<preset>/.save.incoming-…`).
    pub(super) fn remove_stale_common_downloads(&self) {
        let Ok(games) = std::fs::read_dir(self.paths.common_saves_dir()) else {
            return;
        };
        for game in games.flatten() {
            let Ok(presets) = std::fs::read_dir(game.path()) else {
                continue;
            };
            for preset in presets.flatten() {
                let Ok(entries) = std::fs::read_dir(preset.path()) else {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn files(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
        entries
            .iter()
            .map(|(n, sha)| (n.to_string(), sha.to_string()))
            .collect()
    }

    #[test]
    fn preset_keys_are_encoded_into_one_folder_name() {
        assert_eq!(
            encode_preset("save-presets/chapter-3"),
            "save-presets%2Fchapter-3"
        );
        assert_eq!(encode_preset("all_done"), "all_done");
        for key in ["..", ".", "a/../b", ".hidden", "a b/c.d", "~x"] {
            let name = encode_preset(key);
            assert!(!name.contains(['/', '.', '\\']), "{key} → {name}");
            assert!(!name.starts_with('~'), "{key} → {name}");
        }
        let long = "a/".repeat(100) + "b";
        let name = encode_preset(&long);
        assert!(name.starts_with('~') && name.len() == 65, "{name}");
        assert_ne!(name, encode_preset(&("c/".repeat(100) + "b")));
        // Distinct keys, distinct folders.
        assert_ne!(encode_preset("a/b"), encode_preset("a%2Fb"));
    }

    #[test]
    fn only_normalised_preset_keys_are_used() {
        assert!(is_valid_preset_key("save-presets/chapter-3"));
        assert!(is_valid_preset_key("complete"));
        for bad in [
            "",
            "./save-presets",
            "save-presets/",
            "a//b",
            "a\\b",
            "/abs",
            "../up",
            "a/./b",
            "a\nb",
        ] {
            assert!(!is_valid_preset_key(bad), "{bad:?}");
        }
        assert!(!is_valid_preset_key(&"a".repeat(MAX_KEY_LEN + 1)));
    }

    #[test]
    fn a_copy_follows_the_platform_unless_it_holds_progress_it_never_got() {
        let at_v3 = CommonRecord {
            version: 3,
            files: Some(files(&[("s.sav", "a")])),
        };
        let as_v3 = files(&[("s.sav", "a")]);
        let v4 = files(&[("s.sav", "b")]);
        let played = files(&[("s.sav", "p")]);

        // In step.
        assert_eq!(
            plan_common(&at_v3, Some(&as_v3), Some(&as_v3)),
            CommonPlan::UpToDate
        );
        // The package's preset on both sides: nothing to do.
        let fresh = CommonRecord::default();
        assert_eq!(plan_common(&fresh, None, None), CommonPlan::UpToDate);
        // Played on another station: the platform is newer.
        assert_eq!(
            plan_common(&at_v3, Some(&as_v3), Some(&v4)),
            CommonPlan::Download
        );
        assert_eq!(plan_common(&fresh, None, Some(&v4)), CommonPlan::Download);
        // Reset on the website (files: null): back to the package's preset.
        assert_eq!(plan_common(&at_v3, Some(&as_v3), None), CommonPlan::Clear);
        // A copy that went missing is no progress.
        assert_eq!(plan_common(&at_v3, None, Some(&v4)), CommonPlan::Download);
        assert_eq!(plan_common(&at_v3, None, None), CommonPlan::UpToDate);

        // The copy is newer than anything the platform got: played here
        // without remote management, whatever the platform has.
        assert_eq!(
            plan_common(&at_v3, Some(&played), Some(&as_v3)),
            CommonPlan::Upload
        );
        assert_eq!(
            plan_common(&at_v3, Some(&played), Some(&v4)),
            CommonPlan::Upload
        );
        assert_eq!(plan_common(&at_v3, Some(&played), None), CommonPlan::Upload);
        assert_eq!(plan_common(&fresh, Some(&played), None), CommonPlan::Upload);
        // An empty copy is a save too (the game deleted its files).
        assert_eq!(
            plan_common(&at_v3, Some(&BTreeMap::new()), Some(&as_v3)),
            CommonPlan::Upload
        );
    }

    #[test]
    fn records_round_trip_and_default_to_the_package_preset() {
        let record: CommonRecord = serde_json::from_str("{}").unwrap();
        assert_eq!(record, CommonRecord::default());
        assert_eq!((record.version, record.files), (0, None));
        let r = CommonRecord {
            version: 7,
            files: Some(files(&[("Saves/slot1.sav", "a")])),
        };
        let json = serde_json::to_value(&r).unwrap();
        assert_eq!(json["version"], 7);
        assert_eq!(json["files"]["Saves/slot1.sav"], "a");
        assert_eq!(serde_json::from_value::<CommonRecord>(json).unwrap(), r);
    }
}
