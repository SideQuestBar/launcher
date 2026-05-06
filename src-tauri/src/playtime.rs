// SPDX-License-Identifier: GPL-3.0-or-later
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

/// Persistent per-game playtime totals (seconds), stored as a JSON map of
/// `game_id` → `total_seconds`.
///
/// The store is intentionally permissive — a missing or malformed file is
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
    pub fn add(&self, game_id: &str, secs: u64) {
        if secs == 0 {
            return;
        }
        let snapshot = {
            let mut guard = match self.totals.lock() {
                Ok(g) => g,
                Err(e) => {
                    log::warn!("playtime: lock poisoned while adding: {}", e);
                    return;
                }
            };
            let entry = guard.entry(game_id.to_string()).or_insert(0);
            *entry = entry.saturating_add(secs);
            guard.clone()
        };
        if let Err(e) = self.persist(&snapshot) {
            log::warn!("playtime: failed to persist {}: {}", self.path.display(), e);
        }
    }

    /// Returns the total seconds played for `game_id`, or 0 if unknown.
    #[allow(dead_code)]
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
        let tmp_path = self.path.with_extension("json.tmp");
        std::fs::write(&tmp_path, json)?;
        std::fs::rename(&tmp_path, &self.path)?;
        Ok(())
    }
}
