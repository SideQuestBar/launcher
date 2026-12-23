// SPDX-License-Identifier: GPL-3.0-or-later
//! Apply of a staged deployment: at boot, before the game library loads, and
//! while the launcher runs as soon as no game is being played (the remote
//! thread, `Worker::apply_staged`, which then reloads the library).
//!
//! The plan (which packages to replace, remove, keep) is written to
//! `apply-journal.json` before `games/` is touched. Every step is idempotent
//! and decided from what is on disk, so a launcher killed mid-apply finishes
//! the same plan on the next boot (or the next sync):
//!
//! - **replace `id`**: if `pkgs/<id>` exists, copy what the station saved in
//!   the old version into it ([`keep_station_saves`]), move `games/<id>` (if
//!   any) to `trash/<id>`, then `pkgs/<id>` to `games/<id>`. If `pkgs/<id>`
//!   is gone the package was already moved in.
//! - **repair `id`**: move the files staged for it into `games/<id>` where
//!   they are still needed; everything else in the folder stays
//!   ([`super::repair`]).
//! - **remove `id`**: move `games/<id>` to `trash/<id>` if it is still there.
//!
//! Moves are `rename(2)`s within the games filesystem (the staging area lives
//! in `games/.remote-staging`); on `EXDEV` they fall back to copy + rename.
//! Each package is swapped as one directory rename, so `games/<id>` is always
//! either the complete old or the complete new package. Only once every step
//! is done (and flushed) is the trash deleted and `applied.json` written;
//! then `staged.json` and the journal are removed.
//!
//! Packages not listed in the previous `applied.json` are never touched,
//! except for a folder without a manifest that a repair completes. And nothing
//! is while one of them still holds the save files of a game that was cut off
//! ([`super::saves::files_in_package`]): what the game wrote is nowhere else.

use super::client::MAX_UPLOAD_BYTES;
use super::model::{
    io_err, now_iso, read_json, remove_dir_all_if_exists, remove_file_durable, sanitize_rel_path,
    sha256_file, syncfs, write_json_atomic, AppliedDeployment, ApplyJournal, FileEntry,
    PackageEntry, RemotePaths, Repair, StagedDeployment,
};
use super::repair;
use super::saves::files_in_package;
use crate::games::load_game;
use crate::save_files::{self, Matcher, OffLimits};
use std::collections::HashMap;
use std::path::Path;

/// Result of an apply.
#[derive(Debug, Clone, PartialEq)]
pub struct ApplyResult {
    /// The deployment now in effect (the freshly applied one, or the one
    /// applied at an earlier boot). `None` when nothing was ever applied.
    pub applied: Option<AppliedDeployment>,
    /// Revision applied by this call, if any.
    pub newly_applied: Option<String>,
    /// Problem that stopped a staged deployment from being applied, or one of
    /// its packages from being repaired.
    pub error: Option<String>,
    /// Nothing was touched, because a package it replaces, repairs or removes
    /// still holds the save files of a game that was cut off.
    pub waiting: bool,
}

/// Applies `staged.json` (or finishes an interrupted apply). Never fails:
/// errors are reported in [`ApplyResult::error`] and the launcher keeps
/// running with whatever `games/` holds. No game may run meanwhile.
pub fn apply_pending(paths: &RemotePaths) -> ApplyResult {
    let applied: Option<AppliedDeployment> = match read_json(&paths.applied_json()) {
        Ok(a) => a,
        Err(e) => {
            log::error!("remote: {e} - treating no package as managed");
            None
        }
    };

    let journal = match read_json::<ApplyJournal>(&paths.journal_json()) {
        Ok(j) => j,
        Err(e) => {
            // A torn journal can't happen (atomic write); a corrupt one means
            // someone edited it. Without it we can't know the plan, but every
            // step is decided from disk, so rebuilding it from staged.json is
            // safe.
            log::error!("remote: {e} - rebuilding the apply plan");
            None
        }
    };
    let journal = match journal {
        Some(j) if holds_save_files(paths, &j) => return waiting(applied),
        Some(j) => {
            log::warn!(
                "remote: finishing the interrupted apply of revision {}",
                j.staged.deployment.revision
            );
            j
        }
        None => {
            let staged = match read_json::<StagedDeployment>(&paths.staged_json()) {
                Ok(Some(s)) => s,
                Ok(None) => {
                    return ApplyResult {
                        applied,
                        newly_applied: None,
                        error: None,
                        waiting: false,
                    }
                }
                Err(e) => {
                    let _ = remove_file_durable(&paths.staged_json());
                    return ApplyResult {
                        applied,
                        newly_applied: None,
                        error: Some(e),
                        waiting: false,
                    };
                }
            };
            if let Err(e) = check_staged_trees(paths, &staged) {
                // Keep the trees - the next sync re-verifies and reuses them.
                log::error!(
                    "remote: staged revision {} is incomplete ({e}) - not applying it",
                    staged.deployment.revision
                );
                let _ = remove_file_durable(&paths.staged_json());
                return ApplyResult {
                    applied,
                    newly_applied: None,
                    error: Some(format!("staged deployment incomplete: {e}")),
                    waiting: false,
                };
            }
            let journal = plan(paths, applied.as_ref(), staged);
            if holds_save_files(paths, &journal) {
                return waiting(applied);
            }
            if let Err(e) = write_json_atomic(&paths.journal_json(), &journal) {
                return ApplyResult {
                    applied,
                    newly_applied: None,
                    error: Some(format!("cannot write the apply journal: {e}")),
                    waiting: false,
                };
            }
            journal
        }
    };

    match execute(paths, &journal) {
        Ok((now, error)) => {
            log::info!(
                "remote: applied revision {} ({} replaced, {} repaired, {} removed, {} unchanged)",
                now.revision,
                journal.replace.len(),
                journal.repair.len(),
                journal.remove.len(),
                journal.keep.len()
            );
            ApplyResult {
                newly_applied: Some(now.revision.clone()),
                applied: Some(now),
                error,
                waiting: false,
            }
        }
        Err(e) => {
            // The journal stays: the next sync (or boot) retries the remaining steps.
            log::error!("remote: applying revision failed: {e}");
            ApplyResult {
                applied,
                newly_applied: None,
                error: Some(format!("apply failed: {e}")),
                waiting: false,
            }
        }
    }
}

fn holds_save_files(paths: &RemotePaths, journal: &ApplyJournal) -> bool {
    // Repaired ones too: a shipped file put back among the save files would be
    // taken for one of them.
    let mut touched = [&journal.replace, &journal.repair, &journal.remove]
        .into_iter()
        .flatten();
    touched.any(|id| files_in_package(paths, id))
}

fn waiting(applied: Option<AppliedDeployment>) -> ApplyResult {
    ApplyResult {
        applied,
        newly_applied: None,
        error: None,
        waiting: true,
    }
}

/// Cheap completeness check before anything moves: every staged file exists
/// with its expected size. The hashes were verified while staging.
fn check_staged_trees(paths: &RemotePaths, staged: &StagedDeployment) -> Result<(), String> {
    let mut trees = Vec::new();
    for id in &staged.staged_packages {
        let pkg = staged
            .deployment
            .package(id)
            .ok_or_else(|| format!("staged package '{id}' is not in the deployment"))?;
        trees.push(pkg);
    }
    trees.extend(staged.repairs.iter().map(|r| &r.package));
    for pkg in trees {
        let id = &pkg.id;
        let root = paths.staged_pkg(id);
        for f in &pkg.files {
            let p = root.join(sanitize_rel_path(&f.path)?);
            match std::fs::symlink_metadata(&p) {
                Ok(m) if m.is_file() && m.len() == f.size => {}
                _ => return Err(format!("{id}/{} missing or wrong size", f.path)),
            }
        }
    }
    Ok(())
}

pub(crate) fn plan(
    paths: &RemotePaths,
    applied: Option<&AppliedDeployment>,
    staged: StagedDeployment,
) -> ApplyJournal {
    let managed = |id: &str| applied.is_some_and(|a| a.is_managed(id));
    let mut replace = Vec::new();
    let mut keep = Vec::new();
    let mut repair = Vec::new();
    for pkg in &staged.deployment.games {
        if let Some(r) = staged.repairs.iter().find(|r| r.package.id == pkg.id) {
            if r.adopt && !repair::is_adoptable(&paths.live_pkg(&pkg.id)) {
                log::warn!(
                    "remote: games/{} changed since the sync and is not managed - leaving it alone",
                    pkg.id
                );
                continue;
            }
            repair.push(pkg.id.clone());
            continue;
        }
        if staged.staged_packages.contains(&pkg.id) {
            if !managed(&pkg.id) && std::fs::symlink_metadata(paths.live_pkg(&pkg.id)).is_ok() {
                log::warn!(
                    "remote: games/{} appeared since the sync and is not managed - leaving it alone",
                    pkg.id
                );
                continue;
            }
            replace.push(pkg.id.clone());
        } else if managed(&pkg.id) {
            keep.push(pkg.id.clone());
        }
    }
    let remove = applied
        .map(|a| {
            a.games
                .iter()
                .filter(|g| staged.deployment.package(&g.id).is_none())
                .map(|g| g.id.clone())
                .collect()
        })
        .unwrap_or_default();
    ApplyJournal {
        staged,
        replace,
        remove,
        keep,
        repair,
    }
}

fn is_cross_device(e: &std::io::Error) -> bool {
    e.raw_os_error() == Some(libc::EXDEV)
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        let ft = entry.file_type()?;
        if ft.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else if ft.is_file() {
            std::fs::copy(entry.path(), &target)?;
            std::fs::File::open(&target)?.sync_all()?;
        }
    }
    Ok(())
}

/// Moves a package directory into `games/`. Falls back to copying into a
/// hidden sibling and renaming that, so `dst` still appears atomically.
fn move_into_games(paths: &RemotePaths, id: &str, src: &Path, dst: &Path) -> Result<(), String> {
    match std::fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(e) if is_cross_device(&e) => {
            let tmp = paths.games.join(format!(".{id}.remote-tmp"));
            remove_dir_all_if_exists(&tmp).map_err(io_err("cannot remove", &tmp))?;
            copy_tree(src, &tmp).map_err(io_err("cannot copy into", &tmp))?;
            std::fs::rename(&tmp, dst).map_err(io_err("cannot move into", dst))?;
            remove_dir_all_if_exists(src).map_err(io_err("cannot remove", src))
        }
        Err(e) => Err(format!(
            "cannot move {} into {}: {e}",
            src.display(),
            dst.display()
        )),
    }
}

/// Moves `games/<id>` out of the way; deletes it in place when the trash is on
/// another filesystem.
fn move_to_trash(paths: &RemotePaths, id: &str) -> Result<(), String> {
    let live = paths.live_pkg(id);
    if std::fs::symlink_metadata(&live).is_err() {
        return Ok(());
    }
    let trash = paths.trash_dir();
    std::fs::create_dir_all(&trash).map_err(io_err("cannot create", &trash))?;
    let target = trash.join(id);
    remove_dir_all_if_exists(&target).map_err(io_err("cannot remove", &target))?;
    match std::fs::rename(&live, &target) {
        Ok(()) => Ok(()),
        Err(e) if is_cross_device(&e) => {
            remove_dir_all_if_exists(&live).map_err(io_err("cannot remove", &live))
        }
        Err(e) => Err(format!("cannot move {} to the trash: {e}", live.display())),
    }
}

/// The station's own progress in a game that saves inside its package goes
/// along into the version about to replace it: the files the save rules name,
/// unless they are as they came. Guests play on them, and nobody else has
/// them. After an apply that was cut off, they may be in the trash.
///
/// The rules are those of the next version, or of the last one if it has none.
/// What only the last one's name is kept as well, because the game may still
/// look for it in the old place, but not over a file of the next version.
fn keep_station_saves(
    paths: &RemotePaths,
    id: &str,
    applied: Option<&AppliedDeployment>,
) -> Result<(), String> {
    let next = paths.staged_pkg(id);
    let mut last = paths.live_pkg(id);
    if !last.is_dir() {
        last = paths.trash_dir().join(id);
    }
    let came_with_it: HashMap<&Path, &FileEntry> = applied
        .and_then(|a| a.package(id))
        .into_iter()
        .flat_map(|pkg| &pkg.files)
        .map(|f| (Path::new(&f.path), f))
        .collect();
    let mut kept = 0;
    let mut first = true;
    for dir in [&next, &last] {
        let found = dir.canonicalize().ok().and_then(|dir| {
            let game = load_game(&dir).ok()?.game;
            Some((game.saves.clone()?, game, dir))
        });
        let Some((rules, game, dir)) = found else {
            continue;
        };
        let over_shipped = std::mem::take(&mut first);
        let Some(folder) = rules.folder_in_package() else {
            continue;
        };
        let (from, to) = (last.join(&folder), next.join(&folder));
        let files = Matcher::parse(&rules.files)
            .and_then(|matcher| save_files::scan(&from, &matcher, &OffLimits::default()))
            .unwrap_or_else(|e| {
                log::warn!("remote: this station's saves in '{id}' are lost: {e}");
                Vec::new()
            });
        let presets = game.preset_folders();
        let limits: Vec<OffLimits> = game
            .launch_options
            .iter()
            .map(|o| OffLimits::new(&paths.dir, &dir, &o.launcher, &presets))
            .collect();
        for rel in &files {
            let path = folder.join(rel);
            let place = next.join(&path);
            if limits.iter().any(|l| l.covers(&dir.join(&path)))
                || (!over_shipped && place.exists())
                || came_with_it
                    .get(path.as_path())
                    .is_some_and(|f| is_unchanged(&last.join(&path), f))
            {
                continue;
            }
            if let Err(e) = save_files::copy_file(&from, &to, rel) {
                let mut folders = place.ancestors().skip(1).take_while(|p| *p != next);
                if place.is_dir() || folders.any(Path::is_file) {
                    log::warn!("remote: this station's save {rel} of '{id}' has no place any more");
                    continue;
                }
                return Err(format!("cannot keep this station's saves of '{id}': {e}"));
            }
            kept += 1;
        }
    }
    if kept > 0 {
        log::info!("remote: kept {kept} file(s) this station saved in '{id}'");
    }
    Ok(())
}

/// Whether a file of a package is as it came. One that is too large for a
/// save isn't read to find out.
fn is_unchanged(path: &Path, entry: &FileEntry) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.len() == entry.size)
        && (entry.size > MAX_UPLOAD_BYTES || sha256_file(path).is_ok_and(|h| h == entry.sha256))
}

fn replace_package(
    paths: &RemotePaths,
    id: &str,
    applied: Option<&AppliedDeployment>,
) -> Result<(), String> {
    let staged = paths.staged_pkg(id);
    let live = paths.live_pkg(id);
    if !staged.is_dir() {
        return if live.is_dir() {
            Ok(())
        } else {
            Err(format!("staged tree for '{id}' is missing"))
        };
    }
    keep_station_saves(paths, id, applied)?;
    move_to_trash(paths, id)?;
    move_into_games(paths, id, &staged, &live)
}

/// Runs the journal's steps and records the result, along with the first
/// repair that failed. Idempotent.
pub(crate) fn execute(
    paths: &RemotePaths,
    journal: &ApplyJournal,
) -> Result<(AppliedDeployment, Option<String>), String> {
    let applied: Option<AppliedDeployment> = read_json(&paths.applied_json()).unwrap_or_default();
    for id in &journal.replace {
        replace_package(paths, id, applied.as_ref())?;
    }
    // A folder that can't be written to (copied in as root) must not hold the
    // rest of the deployment back; the next sync tries again.
    let mut failed: Vec<(&Repair, String)> = Vec::new();
    for r in &journal.staged.repairs {
        let id = &r.package.id;
        if !journal.repair.contains(id) {
            continue;
        }
        if let Err(e) = repair::restore(paths, r) {
            let error = format!("cannot repair games/{id}: {e}");
            log::warn!("remote: {error}");
            failed.push((r, error));
        }
    }
    for id in &journal.remove {
        move_to_trash(paths, id)?;
    }
    syncfs(&paths.games);
    // Nothing goes back to the old versions from here, and on a full disk the
    // record can't be written before they are gone.
    clean_up(&paths.trash_dir());

    let dep = &journal.staged.deployment;
    let games: Vec<PackageEntry> = dep
        .games
        .iter()
        .filter(|g| {
            [&journal.replace, &journal.keep, &journal.repair]
                .iter()
                .any(|ids| ids.contains(&g.id))
        })
        .filter(|g| {
            let not_adopted = |(r, _): &(&Repair, String)| r.adopt && r.package.id == g.id;
            !failed.iter().any(not_adopted)
        })
        .filter(|g| paths.live_pkg(&g.id).is_dir())
        .cloned()
        .collect();
    let previews = dep
        .preview_ids
        .iter()
        .filter(|id| games.iter().any(|g| &g.id == *id))
        .cloned()
        .collect();
    let applied = AppliedDeployment {
        revision: dep.revision.clone(),
        generated_at: dep.generated_at.clone(),
        applied_at: now_iso(),
        categories: dep.categories.clone(),
        games,
        rejected: dep.rejected.clone(),
        previews,
    };
    let applied_json = paths.applied_json();
    write_json_atomic(&applied_json, &applied).map_err(io_err("cannot write", &applied_json))?;

    let staged_json = paths.staged_json();
    remove_file_durable(&staged_json).map_err(io_err("cannot remove", &staged_json))?;
    let journal_json = paths.journal_json();
    remove_file_durable(&journal_json).map_err(io_err("cannot remove", &journal_json))?;

    // Not what a repair that failed needs again at the next try: it may take
    // days until somebody does something about the reason.
    let pkgs = paths.pkgs_dir();
    for entry in std::fs::read_dir(&pkgs).into_iter().flatten().flatten() {
        let needed = |(r, _): &(&Repair, String)| entry.file_name() == r.package.id.as_str();
        if !failed.iter().any(needed) {
            clean_up(&entry.path());
        }
    }
    let _ = std::fs::remove_dir(&pkgs);
    Ok((applied, failed.into_iter().next().map(|(_, error)| error)))
}

/// Best effort; leftovers are removed by the next sync.
fn clean_up(dir: &Path) {
    if let Err(e) = remove_dir_all_if_exists(dir) {
        log::warn!("remote: cannot clean up {}: {e}", dir.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::sync::tests::{paths, FakeFile, FakeSource};
    use crate::remote::sync::{sync, SyncOutcome};

    fn write(p: &Path, data: &[u8]) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, data).unwrap();
    }

    fn live_ids(paths: &RemotePaths) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(&paths.games)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| !n.starts_with('.'))
            .collect();
        v.sort();
        v
    }

    fn stage(src: &FakeSource, p: &RemotePaths) {
        let applied: Option<AppliedDeployment> = read_json(&p.applied_json()).unwrap();
        let out = sync(src, p, applied.as_ref(), &mut |_, _| {}).unwrap();
        assert!(matches!(out, SyncOutcome::Staged { .. }), "{out:?}");
    }

    #[test]
    fn apply_without_staged_is_a_no_op() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        let r = apply_pending(&p);
        assert_eq!(r.applied, None);
        assert_eq!(r.newly_applied, None);
        assert!(!p.dir.exists(), "nothing staged → nothing written");
    }

    #[test]
    fn previews_are_applied_and_recorded_until_they_are_withdrawn() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        let mut r1 = FakeSource::new(
            "r1",
            &[
                ("celeste", &[("manifest.yaml", b"c1", 0o644)]),
                ("ico.preview", &[("manifest.yaml", b"i1", 0o644)]),
            ],
        );
        let preview = r1.dep.games.pop().unwrap();
        r1.dep.previews.push(preview);
        stage(&r1, &p);
        let applied = apply_pending(&p).applied.unwrap();
        assert_eq!(live_ids(&p), vec!["celeste", "ico.preview"]);
        assert_eq!(applied.previews, ["ico.preview"]);
        assert!(applied.is_managed("ico.preview"));

        let r2 = FakeSource::new("r2", &[("celeste", &[("manifest.yaml", b"c1", 0o644)])]);
        stage(&r2, &p);
        let applied = apply_pending(&p).applied.unwrap();
        assert_eq!(live_ids(&p), vec!["celeste"]);
        assert!(applied.previews.is_empty());
    }

    // REMOTE-03: apply replaces managed packages, removes undeployed managed
    // ones and leaves hand-installed ones alone.
    #[test]
    fn apply_replaces_removes_and_leaves_unmanaged_packages() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        write(&p.live_pkg("local").join("manifest.yaml"), b"mine");

        let r1 = FakeSource::new(
            "r1",
            &[
                ("celeste", &[("manifest.yaml", b"c1", 0o644)]),
                ("old", &[("manifest.yaml", b"o1", 0o644)]),
                ("steady", &[("manifest.yaml", b"s1", 0o644)]),
            ],
        );
        stage(&r1, &p);
        let res = apply_pending(&p);
        assert_eq!(res.newly_applied.as_deref(), Some("r1"));
        assert_eq!(live_ids(&p), vec!["celeste", "local", "old", "steady"]);

        let mut r2 = FakeSource::new(
            "r2",
            &[
                ("celeste", &[("manifest.yaml", b"c2", 0o644)]),
                ("new", &[("manifest.yaml", b"n2", 0o644)]),
            ],
        );
        r2.dep.games.push(r1.dep.package("steady").unwrap().clone());
        stage(&r2, &p);
        let staged: StagedDeployment = read_json(&p.staged_json()).unwrap().unwrap();
        assert_eq!(staged.staged_packages, vec!["celeste", "new"]);

        let res = apply_pending(&p);
        assert_eq!(res.newly_applied.as_deref(), Some("r2"));
        assert_eq!(live_ids(&p), vec!["celeste", "local", "new", "steady"]);
        assert_eq!(
            std::fs::read(p.live_pkg("celeste").join("manifest.yaml")).unwrap(),
            b"c2"
        );
        assert_eq!(
            std::fs::read(p.live_pkg("local").join("manifest.yaml")).unwrap(),
            b"mine"
        );
        let applied = res.applied.unwrap();
        let ids: Vec<_> = applied.games.iter().map(|g| g.id.as_str()).collect();
        assert_eq!(ids, vec!["celeste", "new", "steady"]);
        assert!(!applied.is_managed("local"));
        assert!(!p.staged_json().exists());
        assert!(!p.journal_json().exists());
        assert!(!p.pkgs_dir().exists() && !p.trash_dir().exists());

        // Nothing staged now: the next boot is a no-op.
        assert_eq!(apply_pending(&p).newly_applied, None);
    }

    #[test]
    fn apply_never_replaces_a_package_installed_by_hand_meanwhile() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        let r1 = FakeSource::new("r1", &[("g", &[("manifest.yaml", b"remote", 0o644)])]);
        stage(&r1, &p);
        write(&p.live_pkg("g").join("manifest.yaml"), b"by hand");
        let res = apply_pending(&p);
        assert_eq!(
            std::fs::read(p.live_pkg("g").join("manifest.yaml")).unwrap(),
            b"by hand"
        );
        assert!(!res.applied.unwrap().is_managed("g"));
    }

    // REMOTE-04: a crash at any point mid-apply is finished on the next boot.
    #[test]
    fn interrupted_apply_is_finished_idempotently() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        let r1 = FakeSource::new(
            "r1",
            &[
                ("a", &[("manifest.yaml", b"a1", 0o644)]),
                ("b", &[("manifest.yaml", b"b1", 0o644)]),
                ("gone", &[("manifest.yaml", b"g1", 0o644)]),
            ],
        );
        stage(&r1, &p);
        apply_pending(&p);

        let r2 = FakeSource::new(
            "r2",
            &[
                ("a", &[("manifest.yaml", b"a2", 0o644)]),
                ("b", &[("manifest.yaml", b"b2", 0o644)]),
            ],
        );
        stage(&r2, &p);

        // Simulate a crash after the journal was written and package `a` was
        // half swapped (old copy already in the trash, new one not moved in).
        let applied: AppliedDeployment = read_json(&p.applied_json()).unwrap().unwrap();
        let staged: StagedDeployment = read_json(&p.staged_json()).unwrap().unwrap();
        let journal = plan(&p, Some(&applied), staged);
        write_json_atomic(&p.journal_json(), &journal).unwrap();
        move_to_trash(&p, "a").unwrap();
        assert!(!p.live_pkg("a").exists());

        let res = apply_pending(&p);
        assert_eq!(res.newly_applied.as_deref(), Some("r2"));
        assert_eq!(live_ids(&p), vec!["a", "b"]);
        assert_eq!(
            std::fs::read(p.live_pkg("a").join("manifest.yaml")).unwrap(),
            b"a2"
        );
        assert_eq!(
            std::fs::read(p.live_pkg("b").join("manifest.yaml")).unwrap(),
            b"b2"
        );

        // Crash after applied.json was written but before the journal was
        // removed: re-running changes nothing.
        write_json_atomic(&p.journal_json(), &journal).unwrap();
        let again = apply_pending(&p);
        assert_eq!(again.newly_applied.as_deref(), Some("r2"));
        assert_eq!(live_ids(&p), vec!["a", "b"]);
        assert_eq!(
            std::fs::read(p.live_pkg("a").join("manifest.yaml")).unwrap(),
            b"a2"
        );
        assert!(!p.journal_json().exists());
    }

    /// The record a launch leaves while a game runs on exchanged save files.
    fn cut_off_game(p: &RemotePaths, game: &str, root: &Path) {
        let record = serde_json::json!({
            "playerId": "u1", "sessionId": "S1", "game": game, "slot": 1,
            "emulator": "files", "baseline": {},
            "files": {
                "root": root.canonicalize().unwrap(), "rules": ["*.sav"],
                "offLimits": { "folders": [], "package": "", "files": [] },
                "phase": "mounted",
            },
        });
        write_json_atomic(&p.mounted_save(), &record).unwrap();
    }

    // The files are only in the old package: replacing it first loses what
    // the player just did.
    #[test]
    fn a_package_waits_until_the_save_files_of_a_game_cut_off_in_it_are_out() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        let r1 = FakeSource::new(
            "r1",
            &[
                ("neon", &[("manifest.yaml", b"n1", 0o644)]),
                ("old", &[("manifest.yaml", b"o1", 0o644)]),
            ],
        );
        stage(&r1, &p);
        apply_pending(&p);
        let saves = p.live_pkg("neon").join("build/Saves");
        write(&saves.join("slot1.sav"), b"progress");
        cut_off_game(&p, "neon", &saves);

        // A new version, then the end of the game: both keep.
        let neon2: &[(&str, &[u8], u32)] = &[("manifest.yaml", b"n2", 0o644)];
        for next in [
            FakeSource::new("r2", &[("neon", neon2)]),
            FakeSource::new("r3", &[]),
        ] {
            stage(&next, &p);
            let res = apply_pending(&p);
            assert!(res.waiting);
            assert_eq!((res.newly_applied, res.error), (None, None));
            assert_eq!(res.applied.unwrap().revision, "r1");
            assert_eq!(live_ids(&p), vec!["neon", "old"]);
            assert_eq!(std::fs::read(saves.join("slot1.sav")).unwrap(), b"progress");
            assert!(p.staged_json().exists() && !p.journal_json().exists());
        }

        // The same with an apply that was cut off itself.
        let applied: AppliedDeployment = read_json(&p.applied_json()).unwrap().unwrap();
        let staged: StagedDeployment = read_json(&p.staged_json()).unwrap().unwrap();
        write_json_atomic(&p.journal_json(), &plan(&p, Some(&applied), staged)).unwrap();
        assert!(apply_pending(&p).waiting);
        assert_eq!(live_ids(&p), vec!["neon", "old"]);

        // A record nobody can read might be about any package.
        std::fs::write(p.mounted_save(), b"{ half a rec").unwrap();
        assert!(apply_pending(&p).waiting);

        std::fs::remove_file(p.mounted_save()).unwrap();
        let res = apply_pending(&p);
        assert!(!res.waiting);
        assert_eq!(res.newly_applied.as_deref(), Some("r3"));
        assert!(live_ids(&p).is_empty());
    }

    #[test]
    fn save_files_somewhere_else_hold_no_package_back() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        let r1 = FakeSource::new(
            "r1",
            &[
                ("neon", &[("manifest.yaml", b"n1", 0o644)]),
                ("other", &[("manifest.yaml", b"o1", 0o644)]),
            ],
        );
        stage(&r1, &p);
        apply_pending(&p);
        let revision = |r: &str| {
            let other: &[(&str, &[u8], u32)] = &[("manifest.yaml", r.as_bytes(), 0o644)];
            let mut src = FakeSource::new(r, &[("other", other)]);
            src.dep.games.push(r1.dep.package("neon").unwrap().clone());
            stage(&src, &p);
            apply_pending(&p).newly_applied
        };

        // In a package this deployment leaves as it is.
        let saves = p.live_pkg("neon").join("Saves");
        std::fs::create_dir_all(&saves).unwrap();
        cut_off_game(&p, "neon", &saves);
        assert_eq!(revision("r2").as_deref(), Some("r2"));

        // Outside the games folder.
        let home = dir.path().join("home/Other");
        std::fs::create_dir_all(&home).unwrap();
        cut_off_game(&p, "other", &home);
        assert_eq!(revision("r3").as_deref(), Some("r3"));
    }

    // On a full disk the record can only be written once the old versions
    // are gone.
    #[test]
    fn the_old_versions_are_deleted_before_the_result_is_recorded() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        stage(
            &FakeSource::new("r1", &[("g", &[("manifest.yaml", b"1", 0o644)])]),
            &p,
        );
        apply_pending(&p).applied.unwrap();
        stage(
            &FakeSource::new("r2", &[("g", &[("manifest.yaml", b"2", 0o644)])]),
            &p,
        );
        let staged = read_json(&p.staged_json()).unwrap().unwrap();
        let applied: AppliedDeployment = read_json(&p.applied_json()).unwrap().unwrap();
        let journal = plan(&p, Some(&applied), staged);
        // Stands in for a disk without space.
        std::fs::remove_file(p.applied_json()).unwrap();
        std::fs::create_dir(p.applied_json()).unwrap();
        execute(&p, &journal).unwrap_err();
        assert!(!p.trash_dir().exists());

        std::fs::remove_dir(p.applied_json()).unwrap();
        assert_eq!(execute(&p, &journal).unwrap().0.revision, "r2");
        assert_eq!(
            std::fs::read(p.live_pkg("g").join("manifest.yaml")).unwrap(),
            b"2"
        );
    }

    const NEON: &str = "title: Neon\ndeveloper: D\nplayers: 1\nreleaseDate: 2020\nlaunchers:\n  \
         - type: executable\n    path: data/run.sh\n";
    const SAVES: &str = "saves:\n  folder: data\n  files: ['*', '!*.log']\n";

    /// Version `revision` of `neon`, a game that saves next to its program.
    fn neon(revision: &str, saves: &str, files: &[FakeFile]) -> FakeSource {
        let manifest = format!("{NEON}{saves}# {revision}\n");
        let run = format!("#!/bin/sh\n# {revision}");
        let mut all: Vec<FakeFile> = vec![
            ("manifest.yaml", manifest.as_bytes(), 0o644),
            ("data/run.sh", run.as_bytes(), 0o755),
        ];
        all.extend_from_slice(files);
        FakeSource::new(revision, &[("neon", &all)])
    }

    fn read(p: &RemotePaths, rel: &str) -> String {
        std::fs::read_to_string(p.live_pkg("neon").join(rel)).unwrap()
    }

    /// `neon` with a guest's progress in its folder, and its next version.
    fn played_neon(p: &RemotePaths, next: &FakeSource) {
        let first: &[FakeFile] = &[
            ("data/untouched.ini", b"1", 0o644),
            ("data/default.sav", b"fresh 1", 0o644),
        ];
        stage(&neon("r1", SAVES, first), p);
        apply_pending(p).applied.unwrap();
        let live = p.live_pkg("neon");
        write(&live.join("data/default.sav"), b"played");
        write(&live.join("data/deep/slot1.sav"), b"guest");
        write(&live.join("data/today.log"), b"noise");
        // Not what a game saves, whatever the rules say.
        write(&live.join("data/run.sh"), b"changed by hand");
        stage(next, p);
    }

    #[test]
    fn an_update_keeps_what_the_station_saved_in_the_package() {
        let next: &[FakeFile] = &[
            ("data/untouched.ini", b"2", 0o644),
            ("data/default.sav", b"fresh 2", 0o644),
        ];
        // A version that says nothing about saves goes by the last one.
        for saves in [SAVES, ""] {
            let dir = tempfile::TempDir::new().unwrap();
            let p = paths(&dir);
            played_neon(&p, &neon("r2", saves, next));
            let r = apply_pending(&p);
            assert_eq!(r.newly_applied.as_deref(), Some("r2"), "{:?}", r.error);
            assert_eq!(read(&p, "data/deep/slot1.sav"), "guest");
            assert_eq!(read(&p, "data/default.sav"), "played");
            assert_eq!(read(&p, "data/untouched.ini"), "2");
            assert_eq!(read(&p, "data/run.sh"), "#!/bin/sh\n# r2");
            assert!(read(&p, "manifest.yaml").ends_with("# r2\n"));
            assert!(!p.live_pkg("neon").join("data/today.log").exists());
        }
    }

    // The new version may still look for them in the old place.
    #[test]
    fn an_update_that_saves_somewhere_else_keeps_them_where_they_were() {
        for folder in ["progress", "~/.local/share/Neon"] {
            let dir = tempfile::TempDir::new().unwrap();
            let p = paths(&dir);
            let saves = SAVES.replace("folder: data", &format!("folder: {folder}"));
            let next: &[FakeFile] = &[("data/default.sav", b"fresh 2", 0o644)];
            played_neon(&p, &neon("r2", &saves, next));
            let r = apply_pending(&p);
            assert_eq!(r.newly_applied.as_deref(), Some("r2"), "{:?}", r.error);
            assert_eq!(read(&p, "data/deep/slot1.sav"), "guest", "{folder}");
            // Not what this version saves, so its own.
            assert_eq!(read(&p, "data/default.sav"), "fresh 2", "{folder}");
            assert_eq!(read(&p, "data/run.sh"), "#!/bin/sh\n# r2");
        }
    }

    #[test]
    fn an_update_that_was_cut_off_keeps_them_too() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        played_neon(&p, &neon("r2", SAVES, &[]));
        let staged = read_json(&p.staged_json()).unwrap().unwrap();
        let applied: AppliedDeployment = read_json(&p.applied_json()).unwrap().unwrap();
        write_json_atomic(&p.journal_json(), &plan(&p, Some(&applied), staged)).unwrap();
        move_to_trash(&p, "neon").unwrap();

        let r = apply_pending(&p);
        assert_eq!(r.newly_applied.as_deref(), Some("r2"), "{:?}", r.error);
        assert_eq!(read(&p, "data/deep/slot1.sav"), "guest");
        assert_eq!(read(&p, "data/default.sav"), "played");
    }

    // While a player's files are in the package, the station's own are out of
    // it, so one it came with looks missing.
    #[test]
    fn no_file_is_put_back_among_the_saves_of_a_game_that_was_cut_off() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        let src = neon("r1", SAVES, &[("data/default.sav", b"fresh", 0o644)]);
        stage(&src, &p);
        apply_pending(&p).applied.unwrap();
        let data = p.live_pkg("neon").join("data");
        let default = data.join("default.sav");
        std::fs::remove_file(&default).unwrap();
        cut_off_game(&p, "neon", &data);

        stage(&src, &p);
        assert!(apply_pending(&p).waiting);
        assert!(!default.exists());

        std::fs::remove_file(p.mounted_save()).unwrap();
        write(&default, b"played");
        let r = apply_pending(&p);
        assert_eq!((r.waiting, r.error), (false, None));
        assert_eq!(read(&p, "data/default.sav"), "played");
    }

    // An update must never be stuck on a save.
    #[test]
    fn a_save_whose_place_the_next_version_takes_goes_with_the_old_one() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        let next: &[FakeFile] = &[
            ("data/default.sav/readme.txt", b"a folder now", 0o644),
            ("data/deep", b"a file now", 0o644),
        ];
        played_neon(&p, &neon("r2", SAVES, next));
        let r = apply_pending(&p);
        assert_eq!(r.newly_applied.as_deref(), Some("r2"), "{:?}", r.error);
        assert_eq!(read(&p, "data/default.sav/readme.txt"), "a folder now");
        assert_eq!(read(&p, "data/deep"), "a file now");
    }

    #[test]
    fn incomplete_staging_is_not_applied() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        let r1 = FakeSource::new("r1", &[("g", &[("manifest.yaml", b"abc", 0o644)])]);
        stage(&r1, &p);
        std::fs::remove_file(p.staged_pkg("g").join("manifest.yaml")).unwrap();
        let res = apply_pending(&p);
        assert!(res.error.unwrap().contains("incomplete"));
        assert!(!p.live_pkg("g").exists());
        assert!(!p.staged_json().exists());
    }

    #[test]
    fn copy_tree_fallback_copies_nested_files() {
        let dir = tempfile::TempDir::new().unwrap();
        write(&dir.path().join("src/a/b.txt"), b"x");
        write(&dir.path().join("src/c.txt"), b"y");
        copy_tree(&dir.path().join("src"), &dir.path().join("dst")).unwrap();
        assert_eq!(std::fs::read(dir.path().join("dst/a/b.txt")).unwrap(), b"x");
        assert_eq!(std::fs::read(dir.path().join("dst/c.txt")).unwrap(), b"y");
        assert!(is_cross_device(&std::io::Error::from_raw_os_error(
            libc::EXDEV
        )));
    }
}
