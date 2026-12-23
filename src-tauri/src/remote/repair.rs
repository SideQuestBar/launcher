// SPDX-License-Identifier: GPL-3.0-or-later
//! Finds what is wrong with the package folders in `games/` and puts the
//! deployed files back, one by one: replacing the folder as an update does
//! would delete what the game keeps in it.
//!
//! - A **managed** package gets back every file that is missing, empty or no
//!   longer executable, and its manifest and programs when they changed. Any
//!   other changed file is left alone: a game that rewrites a file it came
//!   with (settings, high scores) looks the same as a damaged one.
//! - A folder **without a manifest** that has the id of a deployed package is
//!   no package yet, so it is completed and managed from then on (*adopted*).
//!   Files the deployment doesn't have stay. A folder with a manifest was
//!   installed by hand and is never touched.
//!
//! [`super::sync`] stages the files, [`super::apply`] calls [`restore`]. What
//! needs repair is decided again there: hours may lie between the two.

use super::model::{
    io_err, sanitize_rel_path, sha256_file, AppliedDeployment, FileEntry, PackageEntry,
    RemotePaths, Repair,
};
use super::sync::{copy_file, prepare_parents, remove_path};
use crate::games::MANIFEST_FILE;
use std::io::ErrorKind;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// Whether `live` is a folder without a manifest. A link is somebody's own
/// arrangement, not a broken package.
pub fn is_adoptable(live: &Path) -> bool {
    std::fs::symlink_metadata(live).is_ok_and(|m| m.is_dir())
        && std::fs::symlink_metadata(live.join(MANIFEST_FILE))
            .is_err_and(|e| e.kind() == ErrorKind::NotFound)
}

fn is_program(f: &FileEntry) -> bool {
    f.mode & 0o111 != 0
        || Path::new(&f.path)
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| {
                ["exe", "dll", "so"]
                    .iter()
                    .any(|p| e.eq_ignore_ascii_case(p))
            })
}

fn same_content(path: &Path, f: &FileEntry) -> bool {
    sha256_file(path).is_ok_and(|sha| sha == f.sha256)
}

/// Whether `f` has to be put back into `root`. Links are followed: a big file
/// moved to another disk, or a save mounted for the game being played, is
/// there. Without `adopt` this is cheap enough for every sync: only the
/// manifest is read.
fn is_broken(root: &Path, f: &FileEntry, adopt: bool) -> bool {
    let Ok(rel) = sanitize_rel_path(&f.path) else {
        return false;
    };
    let path = root.join(&rel);
    let meta = match std::fs::metadata(&path) {
        Ok(m) if m.is_file() => m,
        Ok(_) => return true,
        Err(e) => return matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory),
    };
    if f.mode & 0o111 != 0 && meta.permissions().mode() & 0o111 == 0 {
        return true;
    }
    if adopt || rel == Path::new(MANIFEST_FILE) {
        return meta.len() != f.size || !same_content(&path, f);
    }
    meta.len() != f.size && (meta.len() == 0 || is_program(f))
}

fn is_writable(dir: &Path) -> bool {
    std::ffi::CString::new(dir.as_os_str().as_bytes()).is_ok_and(|dir| {
        // SAFETY: a valid C string that lives until the call returns.
        unsafe { libc::access(dir.as_ptr(), libc::W_OK | libc::X_OK) == 0 }
    })
}

/// Whether a file can be put at `path`, whose folder may not exist yet.
fn can_place(path: &Path) -> bool {
    let mut folders = path.ancestors().skip(1);
    folders.find(|p| p.is_dir()).is_some_and(is_writable)
}

/// The repair `pkg` needs in `games/`, if any.
pub fn needed(paths: &RemotePaths, pkg: &PackageEntry, adopt: bool) -> Option<Repair> {
    let root = paths.live_pkg(&pkg.id);
    let repair = |files: Vec<FileEntry>, blocked: Option<String>| Repair {
        package: PackageEntry {
            files,
            ..pkg.clone()
        },
        adopt,
        blocked,
    };
    // Before every file of a large game is read, at every sync.
    if adopt && !is_writable(&root) {
        return Some(repair(vec![], Some(MANIFEST_FILE.into())));
    }
    let (mut files, blocked): (Vec<_>, Vec<_>) = pkg
        .files
        .iter()
        .filter(|f| is_broken(&root, f, adopt))
        .cloned()
        .partition(|f| can_place(&root.join(&f.path)));
    if adopt && !blocked.is_empty() {
        files.clear();
    }
    (adopt || !files.is_empty() || !blocked.is_empty())
        .then(|| repair(files, blocked.into_iter().next().map(|f| f.path)))
}

/// Whether the platform has to be asked for the whole deployment although its
/// revision is the applied one: a managed package is damaged or gone, or a
/// category lists a game whose folder is missing or has no manifest.
pub fn is_due(paths: &RemotePaths, applied: &AppliedDeployment) -> bool {
    let refused = |id: &str| applied.rejected.iter().any(|r| r.id == id);
    let damaged = |pkg: &PackageEntry| {
        let root = paths.live_pkg(&pkg.id);
        !refused(&pkg.id)
            && (!root.is_dir() || pkg.files.iter().any(|f| is_broken(&root, f, false)))
    };
    let absent = |id: &String| {
        let live = paths.live_pkg(id);
        crate::games::is_valid_game_id(id)
            && !applied.is_managed(id)
            && !refused(id)
            && (std::fs::symlink_metadata(&live).is_err() || is_adoptable(&live))
    };
    applied.games.iter().any(damaged)
        || applied.categories.iter().flat_map(|c| &c.games).any(absent)
}

/// Moves the staged files of `repair` to where they are still needed. The
/// manifest goes last, so that a folder this fails on is still recognised as
/// incomplete. Idempotent.
pub fn restore(paths: &RemotePaths, repair: &Repair) -> Result<(), String> {
    let root = paths.live_pkg(&repair.package.id);
    let staged = paths.staged_pkg(&repair.package.id);
    let mut files: Vec<&FileEntry> = repair.package.files.iter().collect();
    files.sort_by_key(|f| f.path == MANIFEST_FILE);
    for f in files {
        if !is_broken(&root, f, repair.adopt) {
            continue;
        }
        let rel = sanitize_rel_path(&f.path)?;
        let (from, to) = (staged.join(&rel), root.join(&rel));
        if !from.is_file() {
            return Err(format!("the staged {} is missing", f.path));
        }
        if to
            .parent()
            .is_some_and(|p| std::fs::create_dir_all(p).is_err())
        {
            prepare_parents(&root, &rel).map_err(io_err("cannot create parents of", &to))?;
        }
        if to.is_dir() {
            remove_path(&to).map_err(io_err("cannot remove", &to))?;
        }
        place(&from, &to, f.mode)?;
    }
    match &repair.blocked {
        Some(path) => Err(format!("no permission to write {path}")),
        None => Ok(()),
    }
}

fn place(from: &Path, to: &Path, mode: u32) -> Result<(), String> {
    match std::fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::CrossesDevices => {
            let name = to.file_name().unwrap_or_default().to_string_lossy();
            let tmp = to.with_file_name(format!(".{name}.remote-tmp"));
            copy_file(from, &tmp, mode)?;
            std::fs::rename(&tmp, to).map_err(io_err("cannot replace", to))
        }
        Err(e) => Err(io_err("cannot replace", to)(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::apply::{apply_pending, ApplyResult};
    use crate::remote::model::{read_json, CategoryEntry};
    use crate::remote::sync::tests::{paths, sha, FakeFile, FakeSource};
    use crate::remote::sync::{sync, SyncOutcome};

    const FILES: &[FakeFile] = &[
        ("manifest.yaml", b"title: G", 0o644),
        ("cover.png", b"cover", 0o644),
        ("build/game", b"#!/bin/sh", 0o755),
        ("build/data.pak", b"data", 0o644),
        ("build/scores.dat", b"no scores", 0o644),
    ];

    fn source(revision: &str) -> FakeSource {
        let mut src = FakeSource::new(revision, &[("g", FILES)]);
        src.dep.categories.push(CategoryEntry {
            id: "all".into(),
            label: "All".into(),
            games: vec!["g".into()],
            launch_options: Default::default(),
            launch_option_ids: Default::default(),
        });
        src
    }

    fn run_sync(src: &FakeSource, p: &RemotePaths) -> SyncOutcome {
        let applied: Option<AppliedDeployment> = read_json(&p.applied_json()).unwrap();
        src.fetched.borrow_mut().clear();
        sync(src, p, applied.as_ref(), &mut |_, _| {}).unwrap()
    }

    fn sync_and_apply(src: &FakeSource, p: &RemotePaths) -> ApplyResult {
        let out = run_sync(src, p);
        assert!(matches!(out, SyncOutcome::Staged { .. }), "{out:?}");
        apply_pending(p)
    }

    fn write(p: &RemotePaths, rel: &str, data: &[u8]) {
        let path = p.live_pkg("g").join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, data).unwrap();
    }

    fn read(p: &RemotePaths, rel: &str) -> Vec<u8> {
        std::fs::read(p.live_pkg("g").join(rel)).unwrap()
    }

    fn remove(p: &RemotePaths, rel: &str) {
        std::fs::remove_file(p.live_pkg("g").join(rel)).unwrap();
    }

    fn assert_complete(p: &RemotePaths) {
        for (rel, data, mode) in FILES {
            assert_eq!(read(p, rel), *data, "{rel}");
            let meta = std::fs::metadata(p.live_pkg("g").join(rel)).unwrap();
            assert_eq!(meta.permissions().mode() & 0o777, *mode, "{rel}");
        }
    }

    #[test]
    fn a_folder_without_a_manifest_is_completed_and_managed() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        write(&p, "build/data.pak", b"data");
        write(&p, "cover.png", b"cov");
        write(&p, "saves/slot1", b"progress");
        let src = source("r1");

        let res = sync_and_apply(&src, &p);
        assert_eq!(res.error, None);
        assert_complete(&p);
        assert_eq!(read(&p, "saves/slot1"), b"progress");
        assert!(!src.fetched.borrow().contains(&sha(b"data")));
        assert!(res.applied.unwrap().is_managed("g"));
        assert!(!p.journal_json().exists() && !p.pkgs_dir().exists());

        assert_eq!(run_sync(&src, &p), SyncOutcome::Unchanged);
    }

    // The state stations are in that met such a folder before it was repaired.
    #[test]
    fn a_folder_without_a_manifest_is_completed_although_the_revision_is_applied() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        let src = source("r1");
        write(&p, "manifest.yaml", b"by hand");
        let res = sync_and_apply(&src, &p);
        assert!(!res.applied.unwrap().is_managed("g"));
        assert_eq!(read(&p, "manifest.yaml"), b"by hand");
        assert_eq!(run_sync(&src, &p), SyncOutcome::Unchanged);

        remove(&p, "manifest.yaml");
        assert!(sync_and_apply(&src, &p).applied.unwrap().is_managed("g"));
        assert_complete(&p);
    }

    #[test]
    fn missing_and_broken_files_of_a_managed_package_are_restored() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        let src = source("r1");
        sync_and_apply(&src, &p);
        assert_eq!(run_sync(&src, &p), SyncOutcome::Unchanged);

        remove(&p, "manifest.yaml");
        write(&p, "build/data.pak", b"");
        write(&p, "build/game", b"#!/bi");
        remove(&p, "cover.png");
        std::fs::create_dir(p.live_pkg("g").join("cover.png")).unwrap();
        write(&p, "build/settings.ini", b"volume=3");

        let res = sync_and_apply(&src, &p);
        assert_eq!(res.error, None);
        assert_complete(&p);
        assert_eq!(read(&p, "build/settings.ini"), b"volume=3");
        assert_eq!(run_sync(&src, &p), SyncOutcome::Unchanged);
    }

    #[test]
    fn a_changed_manifest_of_the_same_size_and_a_lost_executable_bit_are_restored() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        let src = source("r1");
        sync_and_apply(&src, &p);
        write(&p, "manifest.yaml", b"title: X");
        let game = p.live_pkg("g").join("build/game");
        std::fs::set_permissions(&game, std::fs::Permissions::from_mode(0o644)).unwrap();

        sync_and_apply(&src, &p);
        assert_complete(&p);
        assert_eq!(*src.fetched.borrow(), vec![sha(b"title: G")]);
    }

    #[test]
    fn a_file_the_game_rewrote_is_not_reset() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        let src = source("r1");
        sync_and_apply(&src, &p);
        write(&p, "build/scores.dat", b"AAA 9000 points");
        assert_eq!(run_sync(&src, &p), SyncOutcome::Unchanged);

        remove(&p, "manifest.yaml");
        sync_and_apply(&src, &p);
        assert_eq!(read(&p, "manifest.yaml"), b"title: G");
        assert_eq!(read(&p, "build/scores.dat"), b"AAA 9000 points");
    }

    #[test]
    fn a_deleted_folder_is_installed_again_without_a_new_revision() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        let src = source("r1");
        sync_and_apply(&src, &p);
        std::fs::remove_dir_all(p.live_pkg("g")).unwrap();
        sync_and_apply(&src, &p);
        assert_complete(&p);
    }

    #[test]
    fn a_folder_whose_manifest_arrived_during_the_sync_is_left_alone() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        write(&p, "cover.png", b"mine");
        run_sync(&source("r1"), &p);
        write(&p, "manifest.yaml", b"by hand");

        let res = apply_pending(&p);
        assert!(!res.applied.unwrap().is_managed("g"));
        assert_eq!(read(&p, "manifest.yaml"), b"by hand");
        assert_eq!(read(&p, "cover.png"), b"mine");
        assert!(!p.live_pkg("g").join("build").exists());
    }

    fn chmod(path: &Path, mode: u32) {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    /// Whether this user (root) can write everywhere.
    fn writes_anywhere(dir: &Path) -> bool {
        let locked = dir.join("probe");
        std::fs::create_dir(&locked).unwrap();
        chmod(&locked, 0o555);
        std::fs::write(locked.join("file"), b"").is_ok()
    }

    /// `g`, and a second package that needs no repair.
    fn source_with_other() -> FakeSource {
        let mut src = source("r1");
        let other = FakeSource::new("r1", &[("other", &[("manifest.yaml", b"o", 0o644)])]);
        src.dep.games.extend(other.dep.games);
        src.blobs.extend(other.blobs);
        src
    }

    // Copied in by root. The missing files may be many gigabytes.
    #[test]
    fn nothing_is_downloaded_for_a_folder_that_cannot_be_written_to() {
        let dir = tempfile::TempDir::new().unwrap();
        if writes_anywhere(dir.path()) {
            return;
        }
        let p = paths(&dir);
        let src = source_with_other();
        write(&p, "cover.png", b"cover");
        let live = p.live_pkg("g");
        chmod(&live, 0o555);

        for other in [vec![sha(b"o")], vec![]] {
            let res = sync_and_apply(&src, &p);
            assert_eq!(*src.fetched.borrow(), other);
            let error = res.error.unwrap();
            assert!(error.contains("games/g"), "{error}");
            let applied = res.applied.unwrap();
            assert!(applied.is_managed("other") && !applied.is_managed("g"));
        }

        chmod(&live, 0o755);
        assert_eq!(sync_and_apply(&src, &p).error, None);
        assert_complete(&p);

        // The same with a folder in a managed package.
        remove(&p, "build/data.pak");
        chmod(&live.join("build"), 0o555);
        let res = sync_and_apply(&src, &p);
        chmod(&live.join("build"), 0o755);
        assert!(src.fetched.borrow().is_empty());
        assert!(res.error.unwrap().contains("games/g"));
        assert!(res.applied.unwrap().is_managed("g"));
        assert_eq!(sync_and_apply(&src, &p).error, None);
        assert_complete(&p);
    }

    #[test]
    fn a_folder_that_cannot_be_completed_holds_nothing_else_back() {
        let dir = tempfile::TempDir::new().unwrap();
        if writes_anywhere(dir.path()) {
            return;
        }
        let p = paths(&dir);
        let src = source_with_other();
        write(&p, "cover.png", b"cover");
        run_sync(&src, &p);

        let live = p.live_pkg("g");
        chmod(&live, 0o555);
        let res = apply_pending(&p);
        chmod(&live, 0o755);

        assert!(res.error.unwrap().contains("cannot repair games/g"));
        let applied = res.applied.unwrap();
        assert!(applied.is_managed("other") && !applied.is_managed("g"));
        assert!(!p.journal_json().exists());

        sync_and_apply(&src, &p);
        assert_complete(&p);
    }

    // Whatever the reason is, it may take days until somebody looks at it.
    #[test]
    fn what_was_downloaded_for_a_repair_that_failed_is_kept_for_the_next_try() {
        let dir = tempfile::TempDir::new().unwrap();
        if writes_anywhere(dir.path()) {
            return;
        }
        let p = paths(&dir);
        let src = source("r1");
        sync_and_apply(&src, &p);
        remove(&p, "cover.png");
        write(
            &p,
            "cover.png/mine/notes.txt",
            b"a folder that can't be deleted",
        );
        let mine = p.live_pkg("g").join("cover.png/mine");
        chmod(&mine, 0o555);

        for fetched in [vec![sha(b"cover")], vec![], vec![]] {
            let res = sync_and_apply(&src, &p);
            assert_eq!(*src.fetched.borrow(), fetched);
            assert!(res.error.unwrap().contains("cannot repair games/g"));
        }
        chmod(&mine, 0o755);
        assert_eq!(sync_and_apply(&src, &p).error, None);
        assert!(src.fetched.borrow().is_empty());
        assert_complete(&p);
        assert!(!p.pkgs_dir().exists());
    }

    // Its files may not be on the platform any more, and nothing else would
    // arrive as long as they can't be downloaded.
    #[test]
    fn the_deleted_folder_of_a_version_that_stays_because_the_next_was_refused_holds_nothing_back()
    {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        sync_and_apply(&source("r1"), &p);
        std::fs::remove_dir_all(p.live_pkg("g")).unwrap();

        let mut next = source_with_other();
        next.dep.revision = "r2".into();
        next.dep.games[0].files[0].path = "../manifest.yaml".into();
        next.blobs.retain(|_, data| data.as_slice() == b"o");
        let applied = sync_and_apply(&next, &p).applied.unwrap();
        assert!(applied.is_managed("other") && !applied.is_managed("g"));
        assert_eq!(run_sync(&next, &p), SyncOutcome::Unchanged);
    }

    // "Delete the folder to let the deployment manage it."
    #[test]
    fn a_folder_installed_by_hand_that_was_deleted_is_installed_and_managed() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        let src = source("r1");
        write(&p, "manifest.yaml", b"by hand");
        assert!(!sync_and_apply(&src, &p).applied.unwrap().is_managed("g"));

        std::fs::remove_dir_all(p.live_pkg("g")).unwrap();
        assert!(sync_and_apply(&src, &p).applied.unwrap().is_managed("g"));
        assert_complete(&p);
        assert_eq!(run_sync(&src, &p), SyncOutcome::Unchanged);
    }

    #[test]
    fn a_repair_cut_off_half_way_is_finished() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        write(&p, "cover.png", b"cover");
        run_sync(&source("r1"), &p);
        let staged = read_json(&p.staged_json()).unwrap().unwrap();
        let journal = crate::remote::apply::plan(&p, None, staged);
        crate::remote::model::write_json_atomic(&p.journal_json(), &journal).unwrap();
        // Everything but the journal's removal already happened to these two.
        for rel in ["build/game", "manifest.yaml"] {
            std::fs::create_dir_all(p.live_pkg("g").join("build")).unwrap();
            std::fs::rename(p.staged_pkg("g").join(rel), p.live_pkg("g").join(rel)).unwrap();
        }

        let res = apply_pending(&p);
        assert_eq!(res.error, None);
        assert!(res.applied.unwrap().is_managed("g"));
        assert_complete(&p);
    }

    #[test]
    fn a_restored_file_is_no_hard_link_to_another_live_file() {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        // An update links files of this size.
        let same = vec![7u8; 2 << 20];
        let twins: &[FakeFile] = &[
            ("manifest.yaml", b"m", 0o644),
            ("a.dat", &same, 0o644),
            ("b.dat", &same, 0o644),
        ];
        let src = FakeSource::new("r1", &[("g", twins)]);
        sync_and_apply(&src, &p);
        remove(&p, "b.dat");
        sync_and_apply(&src, &p);
        assert!(src.fetched.borrow().is_empty(), "copied from a.dat");
        let b = std::fs::metadata(p.live_pkg("g").join("b.dat")).unwrap();
        assert_eq!(b.nlink(), 1);
    }

    #[test]
    fn linked_files_and_folders_are_not_broken() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        let src = source("r1");
        sync_and_apply(&src, &p);
        let elsewhere = dir.path().join("big-disk");
        std::fs::rename(p.live_pkg("g").join("build"), &elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, p.live_pkg("g").join("build")).unwrap();
        assert_eq!(run_sync(&src, &p), SyncOutcome::Unchanged);

        std::fs::remove_file(elsewhere.join("data.pak")).unwrap();
        sync_and_apply(&src, &p);
        assert_eq!(std::fs::read(elsewhere.join("data.pak")).unwrap(), b"data");
    }
}
