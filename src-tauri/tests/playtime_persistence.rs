// SPDX-License-Identifier: GPL-3.0-or-later
//! End-to-end persistence tests for `PlaytimeStore`.
//!
//! Covers the LAUNCH-77 / UNIT-R-10 / UNIT-R-11 cases: atomic write via
//! `.json.tmp` + rename, sync_all before rename, and concurrent
//! accumulation across threads.

use sidequest_launcher_lib::playtime::PlaytimeStore;
use std::sync::Arc;
use std::thread;
use tempfile::TempDir;

#[test]
fn writes_round_trip_through_load() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("playtime.json");

    {
        let s = PlaytimeStore::load(path.clone());
        s.add("celeste", 60);
        s.add("hollow_knight", 120);
        s.add("celeste", 30); // accumulates to 90
    }
    // Closure dropped → file is on disk. Re-open and verify.
    let s2 = PlaytimeStore::load(path.clone());
    let snap = s2.all();
    assert_eq!(snap.get("celeste"), Some(&90));
    assert_eq!(snap.get("hollow_knight"), Some(&120));
    assert_eq!(snap.len(), 2);

    // Final file must be the canonical name, not the .tmp.
    assert!(path.exists());
    assert!(leftover_tmp_files(&dir).is_empty());
}

/// Every `*.tmp` sibling left behind in `dir` after a persist. The temp name
/// carries the pid (so two launcher processes can't clobber each other's
/// half-written file), hence the suffix match rather than a fixed name.
fn leftover_tmp_files(dir: &TempDir) -> Vec<String> {
    std::fs::read_dir(dir.path())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".tmp"))
        .collect()
}

#[test]
fn parent_directory_created_lazily() {
    let dir = TempDir::new().unwrap();
    // Point the store at a path under a not-yet-existing subdir.
    let path = dir.path().join("nested/dir/playtime.json");
    let s = PlaytimeStore::load(path.clone());
    s.add("a", 1);
    assert!(path.exists(), "persist must create the parent directory");
}

#[test]
fn concurrent_threads_accumulate_atomically() {
    let dir = TempDir::new().unwrap();
    let s = Arc::new(PlaytimeStore::load(dir.path().join("playtime.json")));

    let mut handles = Vec::new();
    for _ in 0..16 {
        let s = Arc::clone(&s);
        handles.push(thread::spawn(move || {
            for _ in 0..25 {
                s.add("shared", 1);
            }
        }));
    }
    for h in handles {
        h.join().unwrap();
    }

    assert_eq!(s.total("shared"), 16 * 25);

    // And the persisted file must agree (every `add` calls `persist`). This
    // used to be a race: `persist` ran outside the `totals` lock, so a slower
    // thread holding an older snapshot could rename it over a newer one.
    let s2 = PlaytimeStore::load(dir.path().join("playtime.json"));
    assert_eq!(s2.total("shared"), 16 * 25);
    assert!(leftover_tmp_files(&dir).is_empty());
}

#[test]
fn malformed_existing_file_is_treated_as_empty_not_fatal() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("playtime.json");
    std::fs::write(&path, "garbage{,").unwrap();
    let s = PlaytimeStore::load(path.clone());
    assert!(s.all().is_empty());
    // And subsequent writes must succeed and overwrite the garbage.
    s.add("recovered", 5);
    let s2 = PlaytimeStore::load(path);
    assert_eq!(s2.total("recovered"), 5);
}
