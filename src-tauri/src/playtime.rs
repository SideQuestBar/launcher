// SPDX-License-Identifier: GPL-3.0-or-later
use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

/// Persistent per-game playtime totals (seconds), stored as a JSON map of
/// `game_id` → `total_seconds`.
///
/// The store is intentionally permissive - a missing or malformed file is
/// treated as an empty store so the launcher never fails to start because of
/// playtime data.
pub struct PlaytimeStore {
    path: PathBuf,
    totals: Mutex<HashMap<String, u64>>,
}

impl PlaytimeStore {
    /// Loads the store from `path`. Missing or malformed files are logged and
    /// replaced with an empty store; the file is created on the next `add`.
    pub fn load(path: PathBuf) -> Self {
        let totals = match std::fs::read_to_string(&path) {
            Ok(content) => match serde_json::from_str::<HashMap<String, u64>>(&content) {
                Ok(map) => map,
                Err(e) => {
                    log::warn!(
                        "playtime: failed to parse {}: {}; starting fresh",
                        path.display(),
                        e
                    );
                    HashMap::new()
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => HashMap::new(),
            Err(e) => {
                log::warn!(
                    "playtime: failed to read {}: {}; starting fresh",
                    path.display(),
                    e
                );
                HashMap::new()
            }
        };

        Self {
            path,
            totals: Mutex::new(totals),
        }
    }

    /// Adds `secs` to the running total for `game_id`, then persists the file.
    /// Errors during persist are logged but do not propagate.
    ///
    /// The persist runs while the `totals` lock is still held. Snapshotting and
    /// then writing outside the lock let two concurrent adds rename their
    /// snapshots in the opposite order to the one they were taken in, silently
    /// dropping the newer total from disk - and, because both writers shared
    /// one truncating temp file, could also rename a half-written file into
    /// place. Serialising the whole read-modify-write costs one fsync of
    /// contention per session end, which nothing is waiting on.
    pub fn add(&self, game_id: &str, secs: u64) {
        if secs == 0 {
            return;
        }
        let mut guard = crate::util::lock_or_recover(&self.totals);
        let entry = guard.entry(game_id.to_string()).or_insert(0);
        *entry = entry.saturating_add(secs);
        if let Err(e) = self.persist(&guard) {
            log::warn!("playtime: failed to persist {}: {}", self.path.display(), e);
        }
    }

    /// Returns the total seconds played for `game_id`, or 0 if unknown.
    pub fn total(&self, game_id: &str) -> u64 {
        self.totals
            .lock()
            .ok()
            .and_then(|g| g.get(game_id).copied())
            .unwrap_or(0)
    }

    /// Returns a snapshot of all per-game totals.
    pub fn all(&self) -> HashMap<String, u64> {
        self.totals.lock().map(|g| g.clone()).unwrap_or_default()
    }

    fn persist(&self, totals: &HashMap<String, u64>) -> std::io::Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(totals)
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        // Per-process temp name: `add` already serialises writers inside one
        // launcher, but a second launcher process (or a stale one mid-exit)
        // sharing a single `playtime.json.tmp` could still have its truncating
        // write renamed into place by us halfway through.
        let tmp_path = self
            .path
            .with_extension(format!("json.{}.tmp", std::process::id()));
        // fsync the tmp file before rename so an unexpected power loss
        // (unplugged arcade cabinet) doesn't leave playtime.json truncated
        // - without this, the rename may make a zero-byte file visible on
        // ext4 if the buffered write hasn't reached disk yet.
        {
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .open(&tmp_path)?;
            f.write_all(json.as_bytes())?;
            f.sync_all()?;
        }
        std::fs::rename(&tmp_path, &self.path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::thread;
    use tempfile::TempDir;

    fn store_in(dir: &TempDir) -> PlaytimeStore {
        PlaytimeStore::load(dir.path().join("playtime.json"))
    }

    #[test]
    fn load_missing_file_yields_empty_store() {
        let dir = TempDir::new().unwrap();
        let s = store_in(&dir);
        assert!(s.all().is_empty());
        assert_eq!(s.total("anything"), 0);
    }

    #[test]
    fn load_malformed_json_yields_empty_store_without_panic() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("playtime.json");
        std::fs::write(&path, "{not json").unwrap();
        let s = PlaytimeStore::load(path);
        assert!(s.all().is_empty());
    }

    #[test]
    fn add_persists_and_accumulates() {
        let dir = TempDir::new().unwrap();
        let s = store_in(&dir);
        s.add("celeste", 30);
        s.add("celeste", 75);
        assert_eq!(s.total("celeste"), 105);

        // Re-open: the persisted file must round-trip.
        let s2 = store_in(&dir);
        assert_eq!(s2.total("celeste"), 105);
    }

    #[test]
    fn add_zero_is_noop_and_does_not_touch_file() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("playtime.json");
        let s = PlaytimeStore::load(path.clone());
        s.add("hollow_knight", 0);
        assert!(
            !path.exists(),
            "playtime.json must not be written for zero adds"
        );
        assert_eq!(s.total("hollow_knight"), 0);
    }

    /// Every `*.tmp` sibling left behind in `dir` after a persist.
    fn leftover_tmp_files(dir: &TempDir) -> Vec<String> {
        std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".tmp"))
            .collect()
    }

    #[test]
    fn add_writes_via_temp_file_and_renames() {
        // Persist a value, then verify the on-disk file is the canonical name
        // and no temp file survives - i.e. the rename completed. The atomic
        // step itself isn't directly observable in a unit test, but the
        // absence of any `*.tmp` after a successful persist is.
        let dir = TempDir::new().unwrap();
        let s = store_in(&dir);
        s.add("a", 10);
        let final_path = dir.path().join("playtime.json");
        assert!(final_path.exists());
        assert_eq!(leftover_tmp_files(&dir), Vec::<String>::new());
    }

    #[test]
    fn concurrent_adds_leave_disk_in_sync_with_memory() {
        // Regression: `persist` used to run outside the `totals` lock, so two
        // racing adds could rename their snapshots out of order and leave the
        // file holding an older total than memory (or, sharing one truncating
        // temp file, a partial write). Every add now persists under the lock.
        let dir = TempDir::new().unwrap();
        let s = Arc::new(store_in(&dir));
        let mut handles = Vec::new();
        for _ in 0..8 {
            let s = Arc::clone(&s);
            handles.push(thread::spawn(move || {
                for _ in 0..40 {
                    s.add("race", 1);
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }

        assert_eq!(s.total("race"), 8 * 40);
        let reloaded = store_in(&dir);
        assert_eq!(
            reloaded.total("race"),
            8 * 40,
            "on-disk total must match memory after concurrent adds"
        );
        assert_eq!(leftover_tmp_files(&dir), Vec::<String>::new());
    }

    #[test]
    fn concurrent_adds_accumulate_correctly() {
        let dir = TempDir::new().unwrap();
        let s = Arc::new(store_in(&dir));
        let mut handles = Vec::new();
        for _ in 0..8 {
            let s = Arc::clone(&s);
            handles.push(thread::spawn(move || {
                for _ in 0..50 {
                    s.add("multi", 1);
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        assert_eq!(s.total("multi"), 8 * 50);
    }

    #[test]
    fn saturating_total_does_not_overflow() {
        let dir = TempDir::new().unwrap();
        let s = store_in(&dir);
        s.add("g", u64::MAX - 5);
        s.add("g", 100); // would overflow without saturating_add
        assert_eq!(s.total("g"), u64::MAX);
    }

    #[test]
    fn all_returns_snapshot_of_every_game() {
        let dir = TempDir::new().unwrap();
        let s = store_in(&dir);
        s.add("a", 5);
        s.add("b", 7);
        let snap = s.all();
        assert_eq!(snap.get("a"), Some(&5));
        assert_eq!(snap.get("b"), Some(&7));
        assert_eq!(snap.len(), 2);
    }
}
