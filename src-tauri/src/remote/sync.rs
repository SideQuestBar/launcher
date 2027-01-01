// SPDX-License-Identifier: GPL-3.0-or-later
//! Background sync: fetch the deployment, stage every changed package under
//! `<games>/.remote-staging/pkgs/<id>/`, verify every file's SHA-256, then
//! write `staged.json`. Nothing in `games/` is touched here: the swap follows
//! once no game is being played, or at the next boot (see [`super::apply`]).
//!
//! Invariant: while `staged.json` exists, the staged trees match it. A sync
//! that is about to change the trees deletes `staged.json` first and only
//! writes the new one once every file is in place, verified and flushed.
//!
//! Files are sourced, cheapest first, from: a file already staged with the
//! right hash (an interrupted earlier sync), the version of the package that
//! is applied ([`link_or_copy`]), a copy of a file with the same hash in
//! another staged or applied package, and finally `GET /blobs/<sha256>` into
//! a resumable `downloads/<sha256>.part`.
//!
//! A package folder that is damaged, incomplete or gone is staged again even
//! when the deployment itself didn't change (see [`super::repair`]).

use super::client::SyncSource;
use super::model::{
    file_mode, io_err, now_iso, read_json, remove_dir_all_if_exists, remove_file_durable,
    sanitize_rel_path, screen_deployment, sha256_file, syncfs, write_json_atomic,
    AppliedDeployment, Deployment, FileEntry, PackageEntry, RemotePaths, Repair, StagedDeployment,
};
use super::repair;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// What a deployment leaves free on the disk of the games. Players' saves,
/// recorded sessions and logs usually have to fit there as well.
const RESERVE: u64 = 1 << 30;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncOutcome {
    /// `304`, or the staged deployment already matches the server's.
    Unchanged,
    /// The server's deployment is the one applied at boot; any older staging
    /// was discarded.
    UpToDate,
    /// A new deployment is staged, to be applied once no game is being played.
    Staged {
        revision: String,
        packages: usize,
        downloaded_bytes: u64,
    },
}

/// How far the downloads of a sync are.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Progress {
    pub bytes_done: u64,
    pub bytes_total: u64,
    /// What came over the network in this sync. `bytes_done` also counts what
    /// an interrupted one had left.
    pub received: u64,
    /// The packages that change, in the order they are downloaded.
    pub packages: Vec<PackageProgress>,
}

/// The downloads of one package. A file that several need counts for the
/// first, and what the station has already for none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageProgress {
    pub id: String,
    pub bytes_done: u64,
    pub bytes_total: u64,
}

/// Removes `staged.json` and every staged tree / download.
pub fn discard_staged(paths: &RemotePaths) -> Result<(), String> {
    let staged = paths.staged_json();
    remove_file_durable(&staged).map_err(io_err("cannot remove", &staged))?;
    for dir in [paths.pkgs_dir(), paths.downloads_dir(), paths.trash_dir()] {
        remove_dir_all_if_exists(&dir).map_err(io_err("cannot remove", &dir))?;
    }
    let _ = std::fs::remove_dir(&paths.staging);
    Ok(())
}

/// Whether `pkg` is the version that was installed last.
fn is_applied(pkg: &PackageEntry, applied: Option<&AppliedDeployment>) -> bool {
    applied
        .and_then(|a| a.package(&pkg.id))
        .is_some_and(|m| m.version == pkg.version && m.files == pkg.files)
}

/// One sync attempt. `progress` is told about the downloads.
pub fn sync(
    src: &dyn SyncSource,
    paths: &RemotePaths,
    applied: Option<&AppliedDeployment>,
    progress: &mut dyn FnMut(&Progress),
) -> Result<SyncOutcome, String> {
    let free = || super::metrics::filesystem(&paths.games).map(|(_, free, _)| free);
    sync_into(src, paths, applied, progress, &free)
}

/// [`sync`], with what is free on the disk of the games.
fn sync_into(
    src: &dyn SyncSource,
    paths: &RemotePaths,
    applied: Option<&AppliedDeployment>,
    progress: &mut dyn FnMut(&Progress),
    free: &dyn Fn() -> Option<u64>,
) -> Result<SyncOutcome, String> {
    // An apply that failed left its journal; it refers to the staged
    // trees, so they must stay exactly as they are until it is finished.
    if paths.journal_json().exists() {
        return Err(
            "the last apply did not finish - it is completed once no game is being played".into(),
        );
    }
    let staged: Option<StagedDeployment> = read_json(&paths.staged_json()).unwrap_or_else(|e| {
        log::warn!("remote: {e} - re-staging");
        None
    });
    let etag = staged
        .as_ref()
        .map(|s| s.deployment.revision.as_str())
        .or(applied
            .filter(|a| !repair::is_due(paths, a))
            .map(|a| a.revision.as_str()));

    let Some(dep) = src.deployment(etag).map_err(|e| e.to_string())? else {
        // Without staged.json the ETag was the applied revision, so anything
        // left in the staging area is a failed sync's partial download.
        if staged.is_none() && paths.staging.exists() {
            discard_staged(paths)?;
        }
        return Ok(SyncOutcome::Unchanged);
    };
    let dep = screen_deployment(dep, applied).map_err(|e| format!("deployment rejected: {e}"))?;

    let (to_stage, repairs) = changes(paths, applied, &dep);
    if applied.is_some_and(|a| a.revision == dep.revision)
        && to_stage.is_empty()
        && repairs.is_empty()
    {
        if staged.is_some() || paths.staging.exists() {
            discard_staged(paths)?;
        }
        return Ok(SyncOutcome::UpToDate);
    }
    if staged.as_ref().is_some_and(|s| s.deployment == dep) {
        return Ok(SyncOutcome::Unchanged);
    }

    let staged_json = paths.staged_json();
    remove_file_durable(&staged_json).map_err(io_err("cannot remove", &staged_json))?;

    let sources: Vec<Source> = to_stage
        .iter()
        .map(|pkg| Source { pkg, link: true })
        .chain(repairs.iter().map(|r| Source {
            pkg: &r.package,
            link: false,
        }))
        .collect();
    let downloaded_bytes = if sources.is_empty() {
        for dir in [paths.pkgs_dir(), paths.downloads_dir()] {
            remove_dir_all_if_exists(&dir).map_err(io_err("cannot remove", &dir))?;
        }
        0
    } else {
        stage_packages(src, paths, applied, &sources, progress, free).inspect_err(|_| {
            // What was downloaded so far is there for the next try, unless
            // the station needs the space more.
            if free().is_some_and(|free| free < RESERVE) {
                log::warn!("remote: the disk is full - deleting what was downloaded so far");
                if let Err(e) = discard_staged(paths) {
                    log::warn!("remote: {e}");
                }
            }
        })?
    };

    let staged = StagedDeployment {
        deployment: dep.clone(),
        staged_at: now_iso(),
        staged_packages: to_stage.iter().map(|p| p.id.clone()).collect(),
        repairs,
    };
    if paths.staging.exists() {
        syncfs(&paths.staging);
    }
    write_json_atomic(&staged_json, &staged).map_err(io_err("cannot write", &staged_json))?;
    Ok(SyncOutcome::Staged {
        revision: dep.revision,
        packages: staged.staged_packages.len(),
        downloaded_bytes,
    })
}

/// The packages of `dep` to install or replace, and those that only get
/// files back.
fn changes<'a>(
    paths: &RemotePaths,
    applied: Option<&AppliedDeployment>,
    dep: &'a Deployment,
) -> (Vec<&'a PackageEntry>, Vec<Repair>) {
    let mut to_stage = Vec::new();
    let mut repairs = Vec::new();
    for pkg in &dep.games {
        let live = paths.live_pkg(&pkg.id);
        let same = is_applied(pkg, applied);
        // The platform may no longer have the files of a version that stays
        // only because the new one was refused.
        if same && dep.rejected.iter().any(|r| r.id == pkg.id) {
            continue;
        }
        if same && live.is_dir() {
            if let Some(repair) = repair::needed(paths, pkg, false) {
                if let Some(first) = repair.package.files.first() {
                    log::warn!(
                        "remote: games/{} is damaged - restoring {} file(s), first {}",
                        pkg.id,
                        repair.package.files.len(),
                        first.path
                    );
                }
                repairs.push(repair);
            }
            continue;
        }
        let managed = applied.is_some_and(|a| a.is_managed(&pkg.id));
        if managed || std::fs::symlink_metadata(&live).is_err() {
            to_stage.push(pkg);
        } else if repair::is_adoptable(&live) {
            if let Some(repair) = repair::needed(paths, pkg, true) {
                if repair.blocked.is_none() {
                    log::warn!(
                        "remote: games/{} has no manifest - completing it with {} file(s) of the \
                         deployment, which manages it from now on",
                        pkg.id,
                        repair.package.files.len()
                    );
                }
                repairs.push(repair);
            }
        } else {
            log::warn!(
                "remote: games/{} was installed by hand, not by remote management - leaving it \
                 alone (delete the folder to let the deployment manage it)",
                pkg.id
            );
        }
    }
    (to_stage, repairs)
}

/// A package whose files are staged.
struct Source<'a> {
    pkg: &'a PackageEntry,
    /// Whether staged files may be hard links to live ones. Not for a repair:
    /// the live file stays, and a game writing to one would change both.
    link: bool,
}

/// A blob still to be fetched, with the files it becomes.
struct Pending {
    size: u64,
    /// The package it counts for: the first that needs it.
    package: usize,
    targets: Vec<Target>,
}

struct Target {
    dest: PathBuf,
    mode: u32,
}

/// Refuses to write `bytes` when that would eat into the [`RESERVE`].
fn check_space(bytes: u64, free: Option<u64>) -> Result<(), String> {
    let Some(free) = free.filter(|_| bytes > 0) else {
        return Ok(());
    };
    if bytes <= free.saturating_sub(RESERVE) {
        return Ok(());
    }
    let size = |n: u64| match n {
        ..1_000_000_000 => format!("{} MB", n.div_ceil(1_000_000)),
        _ => format!("{:.1} GB", n as f64 / 1e9),
    };
    Err(format!(
        "not enough disk space: the deployment needs {} more, {} are free and {} have to stay free",
        size(bytes),
        size(free),
        size(RESERVE)
    ))
}

/// What staging these packages will write: downloads, and the copies that
/// take space. Goes by names and sizes, so that a deployment which doesn't
/// fit isn't found out by reading every file, again at every try.
fn bytes_to_write(
    paths: &RemotePaths,
    applied: Option<&AppliedDeployment>,
    to_stage: &[Source],
    shared: bool,
) -> u64 {
    let len = |path: &Path| std::fs::symlink_metadata(path).map_or(0, |m| m.len());
    let installed = |pkg: &PackageEntry, f: &FileEntry| {
        let path = paths.live_pkg(&pkg.id).join(&f.path);
        std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.len() == f.size)
    };
    // The packages that have the content of a blob, installed or by then.
    let mut here: HashMap<&str, Vec<&str>> = HashMap::new();
    for pkg in applied.map(|a| a.games.as_slice()).unwrap_or_default() {
        for f in pkg.files.iter().filter(|f| installed(pkg, f)) {
            here.entry(&f.sha256).or_default().push(&pkg.id);
        }
    }
    let mut total: u64 = 0;
    for Source { pkg, link } in to_stage {
        for f in &pkg.files {
            let staged = paths.staged_pkg(&pkg.id).join(&f.path);
            let part = paths.downloads_dir().join(format!("{}.part", f.sha256));
            let bytes = match here.get(f.sha256.as_str()) {
                _ if std::fs::symlink_metadata(&staged).is_ok_and(|m| m.len() == f.size) => 0,
                None => f.size.saturating_sub(len(&part)),
                Some(_) if shared => 0,
                Some(ids) if *link && f.size > COPY_BELOW && ids.contains(&pkg.id.as_str()) => 0,
                Some(_) => f.size,
            };
            here.entry(&f.sha256).or_default();
            total = total.saturating_add(bytes);
        }
    }
    total
}

fn stage_packages(
    src: &dyn SyncSource,
    paths: &RemotePaths,
    applied: Option<&AppliedDeployment>,
    to_stage: &[Source],
    progress: &mut dyn FnMut(&Progress),
    free: &dyn Fn() -> Option<u64>,
) -> Result<u64, String> {
    let pkgs = paths.pkgs_dir();
    let downloads = paths.downloads_dir();
    for dir in [&pkgs, &downloads] {
        std::fs::create_dir_all(dir).map_err(io_err("cannot create", dir))?;
    }
    remove_dir_all_if_exists(&paths.trash_dir()).ok();

    // Drop trees of packages this deployment doesn't stage.
    let wanted: HashSet<&str> = to_stage.iter().map(|s| s.pkg.id.as_str()).collect();
    for entry in std::fs::read_dir(&pkgs).map_err(io_err("cannot read", &pkgs))? {
        let entry = entry.map_err(io_err("cannot read", &pkgs))?;
        let keep = entry
            .file_name()
            .to_str()
            .is_some_and(|n| wanted.contains(n));
        if !keep {
            let p = entry.path();
            remove_path(&p).map_err(io_err("cannot remove", &p))?;
        }
    }
    // Partial downloads nobody needs any more.
    let blobs: HashSet<String> = to_stage
        .iter()
        .flat_map(|s| &s.pkg.files)
        .map(|f| format!("{}.part", f.sha256))
        .collect();
    for entry in std::fs::read_dir(&downloads).map_err(io_err("cannot read", &downloads))? {
        let entry = entry.map_err(io_err("cannot read", &downloads))?;
        if !blobs.contains(&*entry.file_name().to_string_lossy()) {
            let p = entry.path();
            remove_path(&p).map_err(io_err("cannot remove", &p))?;
        }
    }
    let shared = shares_blocks(&downloads);
    check_space(bytes_to_write(paths, applied, to_stage, shared), free())?;

    // sha256 → the live files of the applied deployment with that content,
    // each with its package.
    let mut local: HashMap<&str, Vec<(&str, PathBuf)>> = HashMap::new();
    for pkg in applied.map(|a| a.games.as_slice()).unwrap_or_default() {
        for f in &pkg.files {
            if let Ok(rel) = sanitize_rel_path(&f.path) {
                let live = paths.live_pkg(&pkg.id).join(rel);
                local.entry(&f.sha256).or_default().push((&pkg.id, live));
            }
        }
    }

    let mut placed: HashMap<String, PathBuf> = HashMap::new();
    let mut pending: HashMap<String, Pending> = HashMap::new();
    let mut pending_order: Vec<String> = Vec::new();
    let mut trees: Vec<(PathBuf, HashSet<PathBuf>)> = Vec::new();

    for (package, Source { pkg, link }) in to_stage.iter().enumerate() {
        let root = paths.staged_pkg(&pkg.id);
        std::fs::create_dir_all(&root).map_err(io_err("cannot create", &root))?;
        let mut expected: HashSet<PathBuf> = HashSet::new();
        for f in &pkg.files {
            let rel = sanitize_rel_path(&f.path)?;
            let dest = root.join(&rel);
            expected.insert(rel.clone());
            prepare_parents(&root, &rel).map_err(io_err("cannot create parents of", &dest))?;
            if verified_file(&dest, f) && (*link || !is_linked(&dest)) {
                ensure_own_mode(&dest, f.mode)?;
                placed.entry(f.sha256.clone()).or_insert(dest);
                continue;
            }
            remove_path(&dest).map_err(io_err("cannot remove", &dest))?;
            let live = local.get(f.sha256.as_str()).map(Vec::as_slice);
            let live = |own: bool| {
                live.unwrap_or_default()
                    .iter()
                    .filter(|(id, _)| (*id == pkg.id) == own)
                    .map(|(_, path)| path)
                    .find(|path| verified_file(path, f))
            };
            if let Some(from) = live(true) {
                if *link {
                    link_or_copy(from, &dest, f.mode, shared)?;
                } else {
                    copy_file(from, &dest, f.mode)?;
                }
                placed.entry(f.sha256.clone()).or_insert(dest);
                continue;
            }
            if let Some(from) = placed.get(&f.sha256).or_else(|| live(false)) {
                copy_file(from, &dest, f.mode)?;
                placed.entry(f.sha256.clone()).or_insert(dest);
                continue;
            }
            let slot = pending.entry(f.sha256.clone()).or_insert_with(|| {
                pending_order.push(f.sha256.clone());
                Pending {
                    size: f.size,
                    package,
                    targets: Vec::new(),
                }
            });
            slot.targets.push(Target { dest, mode: f.mode });
        }
        trees.push((root, expected));
    }

    let mut state = Progress {
        bytes_total: pending.values().map(|blob| blob.size).sum(),
        packages: to_stage
            .iter()
            .map(|Source { pkg, .. }| PackageProgress {
                id: pkg.id.clone(),
                bytes_done: 0,
                bytes_total: 0,
            })
            .collect(),
        ..Progress::default()
    };
    for blob in pending.values() {
        state.packages[blob.package].bytes_total += blob.size;
    }
    progress(&state);
    for sha in &pending_order {
        let Pending {
            size,
            package,
            targets,
        } = &pending[sha];
        let part = downloads.join(format!("{sha}.part"));
        let left = size.saturating_sub(std::fs::metadata(&part).map_or(0, |m| m.len()));
        check_space(left, free())?;
        let (done, of_package) = (state.bytes_done, state.packages[*package].bytes_done);
        let mut before = None;
        src.fetch_blob(sha, &part, *size, &mut |cur| {
            // The first call tells what was there already.
            state.received += cur.saturating_sub(before.replace(cur).unwrap_or(cur));
            state.bytes_done = done + cur;
            state.packages[*package].bytes_done = of_package + cur;
            progress(&state);
        })
        .map_err(|e| format!("download of blob {sha} failed: {e}"))?;
        let got = sha256_file(&part).map_err(io_err("cannot read", &part))?;
        if got != *sha {
            let _ = std::fs::remove_file(&part);
            return Err(format!(
                "blob {sha} failed verification (got sha256 {got}) - discarded"
            ));
        }
        let mut first: Option<&Path> = None;
        for t in targets {
            match first {
                None => {
                    std::fs::rename(&part, &t.dest).map_err(io_err("cannot move into", &t.dest))?;
                    set_mode(&t.dest, t.mode)?;
                    first = Some(&t.dest);
                }
                Some(from) => copy_file(from, &t.dest, t.mode)?,
            }
        }
        state.bytes_done = done + size;
        state.packages[*package].bytes_done = of_package + size;
        progress(&state);
    }
    // Last, so the parent directories of pending files aren't pruned as empty.
    for (root, expected) in &trees {
        prune_tree(root, Path::new(""), expected).map_err(io_err("cannot clean up", root))?;
    }
    remove_dir_all_if_exists(&downloads).map_err(io_err("cannot remove", &downloads))?;
    Ok(state.bytes_total)
}

/// Whether `path` is a regular file with `entry`'s size and hash.
fn verified_file(path: &Path, entry: &FileEntry) -> bool {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.is_file() && m.len() == entry.size => {
            sha256_file(path).is_ok_and(|h| h == entry.sha256)
        }
        _ => false,
    }
}

fn is_linked(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.nlink() > 1)
}

fn set_mode(path: &Path, mode: u32) -> Result<(), String> {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(file_mode(mode)))
        .map_err(io_err("cannot chmod", path))
}

/// Sets `mode` on an already staged file. A staged file may be a hard link to
/// the live package, and a chmod would change the live file too - so a
/// linked file whose mode must change is replaced by a private copy first.
fn ensure_own_mode(path: &Path, mode: u32) -> Result<(), String> {
    let meta = std::fs::metadata(path).map_err(io_err("cannot stat", path))?;
    if meta.permissions().mode() & 0o777 == file_mode(mode) {
        return Ok(());
    }
    if meta.nlink() > 1 {
        let tmp = path.with_extension("remote-unlink.tmp");
        copy_file(path, &tmp, mode)?;
        return std::fs::rename(&tmp, path).map_err(io_err("cannot replace", path));
    }
    set_mode(path, mode)
}

pub(super) fn remove_path(path: &Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(path),
        Ok(_) => std::fs::remove_file(path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Makes every ancestor of `root/rel` a real directory, replacing a file (or
/// symlink) left there by an older staging of the package.
pub(super) fn prepare_parents(root: &Path, rel: &Path) -> std::io::Result<()> {
    let mut cur = root.to_path_buf();
    let Some(parent) = rel.parent() else {
        return Ok(());
    };
    for comp in parent.components() {
        cur.push(comp);
        match std::fs::symlink_metadata(&cur) {
            Ok(m) if m.is_dir() => continue,
            Ok(_) => std::fs::remove_file(&cur)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        std::fs::create_dir(&cur)?;
    }
    Ok(())
}

/// Files up to this size are copied even where that takes space.
const COPY_BELOW: u64 = 1024 * 1024;

/// Whether copies on the file system of `dir` share their blocks until one of
/// them is written to (btrfs, XFS).
fn shares_blocks(dir: &Path) -> bool {
    let (from, to) = (dir.join("clone-test"), dir.join("clone-test.copy"));
    let clone = || -> std::io::Result<bool> {
        std::fs::write(&from, [0; 4096])?;
        let (src, dst) = (std::fs::File::open(&from)?, std::fs::File::create(&to)?);
        // SAFETY: both files stay open during the call.
        Ok(unsafe { libc::ioctl(dst.as_raw_fd(), libc::FICLONE, src.as_raw_fd()) } == 0)
    };
    let shares = clone().unwrap_or(false);
    let _ = std::fs::remove_file(&from);
    let _ = std::fs::remove_file(&to);
    shares
}

pub(super) fn copy_file(from: &Path, to: &Path, mode: u32) -> Result<(), String> {
    std::fs::copy(from, to).map_err(io_err("cannot copy to", to))?;
    set_mode(to, mode)?;
    std::fs::File::open(to)
        .and_then(|f| f.sync_all())
        .map_err(io_err("cannot flush", to))
}

/// Takes over an unchanged file of the version that is applied: a copy, or a
/// hard link for a large file whose copy would take its space twice. Never
/// for a small one, because games write to the settings and saves they came
/// with and a link would change both versions, nor for one with another name
/// already, because older launchers linked files into several packages. A
/// link shares the mode as well.
fn link_or_copy(from: &Path, to: &Path, mode: u32, shared: bool) -> Result<(), String> {
    let link = !shared
        && std::fs::metadata(from).is_ok_and(|m| {
            m.len() > COPY_BELOW
                && m.nlink() == 1
                && m.permissions().mode() & 0o777 == file_mode(mode)
        });
    if link && std::fs::hard_link(from, to).is_ok() {
        return Ok(());
    }
    copy_file(from, to, mode)
}

/// Removes everything under `root/rel` that isn't in `expected`. Returns
/// whether the directory ended up empty.
fn prune_tree(root: &Path, rel: &Path, expected: &HashSet<PathBuf>) -> std::io::Result<bool> {
    let dir = root.join(rel);
    let mut empty = true;
    for entry in std::fs::read_dir(&dir)? {
        let entry = entry?;
        let child_rel = rel.join(entry.file_name());
        let ft = entry.file_type()?;
        if ft.is_dir() {
            if prune_tree(root, &child_rel, expected)? {
                std::fs::remove_dir(entry.path())?;
            } else {
                empty = false;
            }
        } else if expected.contains(&child_rel) {
            empty = false;
        } else {
            std::fs::remove_file(entry.path())?;
        }
    }
    Ok(empty)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::remote::client::ApiError;
    use crate::remote::model::to_hex;
    use sha2::{Digest, Sha256};
    use std::cell::RefCell;

    pub(crate) fn sha(data: &[u8]) -> String {
        to_hex(&Sha256::digest(data))
    }

    /// In-memory platform: one deployment plus its blobs.
    pub(crate) struct FakeSource {
        pub dep: Deployment,
        pub blobs: HashMap<String, Vec<u8>>,
        pub fetched: RefCell<Vec<String>>,
        /// Corrupt the next download of this blob.
        pub corrupt: RefCell<Option<String>>,
    }

    /// `(path, content, mode)`.
    pub(crate) type FakeFile<'a> = (&'a str, &'a [u8], u32);

    impl FakeSource {
        pub(crate) fn new(revision: &str, packages: &[(&str, &[FakeFile])]) -> Self {
            let mut blobs = HashMap::new();
            let games = packages
                .iter()
                .map(|(id, files)| PackageEntry {
                    id: id.to_string(),
                    version: format!("{revision}-{id}"),
                    files: files
                        .iter()
                        .map(|(path, data, mode)| {
                            blobs.insert(sha(data), data.to_vec());
                            FileEntry {
                                path: path.to_string(),
                                sha256: sha(data),
                                size: data.len() as u64,
                                mode: *mode,
                            }
                        })
                        .collect(),
                })
                .collect();
            Self {
                dep: Deployment {
                    revision: revision.into(),
                    generated_at: None,
                    categories: vec![],
                    games,
                    rejected: vec![],
                    previews: vec![],
                    preview_ids: vec![],
                },
                blobs,
                fetched: RefCell::new(Vec::new()),
                corrupt: RefCell::new(None),
            }
        }
    }

    impl SyncSource for FakeSource {
        fn deployment(&self, inm: Option<&str>) -> Result<Option<Deployment>, ApiError> {
            if inm == Some(self.dep.revision.as_str()) {
                return Ok(None);
            }
            Ok(Some(self.dep.clone()))
        }
        fn fetch_blob(
            &self,
            sha256: &str,
            part: &Path,
            _size: u64,
            progress: &mut dyn FnMut(u64),
        ) -> Result<(), ApiError> {
            self.fetched.borrow_mut().push(sha256.to_string());
            let mut data = self.blobs[sha256].clone();
            if self.corrupt.borrow().as_deref() == Some(sha256) {
                *self.corrupt.borrow_mut() = None;
                if let Some(b) = data.first_mut() {
                    *b ^= 0xff;
                }
            }
            std::fs::write(part, &data).unwrap();
            progress(data.len() as u64);
            Ok(())
        }
    }

    pub(crate) fn paths(dir: &tempfile::TempDir) -> RemotePaths {
        let games = dir.path().join("games");
        std::fs::create_dir_all(&games).unwrap();
        RemotePaths::new(&dir.path().join("appdata"), &games)
    }

    fn install(p: &RemotePaths, id: &str, manifest: &[u8]) {
        std::fs::create_dir_all(p.live_pkg(id)).unwrap();
        std::fs::write(p.live_pkg(id).join("manifest.yaml"), manifest).unwrap();
    }

    #[test]
    fn progress_is_told_for_each_package_that_changes() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        let old: &[FakeFile] = &[("manifest.yaml", b"title: Same", 0o644)];
        let v1 = FakeSource::new("r1", &[("same", old)]);
        sync(&v1, &p, None, &mut |_| {}).unwrap();
        crate::remote::apply::apply_pending(&p);
        let mut v2 = FakeSource::new(
            "r2",
            &[
                ("same", old),
                (
                    "celeste",
                    &[
                        ("manifest.yaml", b"title: C", 0o644),
                        ("lib", b"0123456789", 0o644),
                    ],
                ),
                (
                    "hades",
                    &[
                        ("manifest.yaml", b"title: Hades", 0o644),
                        ("lib", b"0123456789", 0o644),
                    ],
                ),
                ("copy", old),
            ],
        );
        v2.dep.games[0].version = v1.dep.games[0].version.clone();

        let mut seen: Vec<Progress> = Vec::new();
        let applied = applied(&v1.dep);
        sync(&v2, &p, Some(&applied), &mut |now| seen.push(now.clone())).unwrap();
        let told = |now: &Progress| {
            now.packages
                .iter()
                .map(|g| (g.id.clone(), g.bytes_done, g.bytes_total))
                .collect::<Vec<_>>()
        };
        let list = |celeste, hades| {
            vec![
                ("celeste".to_string(), celeste, 18),
                // Everything in it is on the station already.
                ("copy".to_string(), 0, 0),
                // The library is loaded once, for the first that needs it.
                ("hades".to_string(), hades, 12),
            ]
        };
        assert_eq!(told(&seen[0]), list(0, 0));
        assert!(seen.iter().any(|now| told(now) == list(18, 0)));
        let last = seen.last().unwrap();
        assert_eq!(told(last), list(18, 12));
        for now in &seen {
            let sum: u64 = now.packages.iter().map(|g| g.bytes_done).sum();
            assert_eq!((now.bytes_done, now.bytes_total), (sum, 30));
        }
    }

    /// A download that an earlier sync had begun.
    struct Resumed(FakeSource);
    impl SyncSource for Resumed {
        fn deployment(&self, inm: Option<&str>) -> Result<Option<Deployment>, ApiError> {
            self.0.deployment(inm)
        }
        fn fetch_blob(
            &self,
            sha256: &str,
            part: &Path,
            size: u64,
            progress: &mut dyn FnMut(u64),
        ) -> Result<(), ApiError> {
            progress(size - 4);
            progress(size - 1);
            self.0.fetch_blob(sha256, part, size, progress)
        }
    }

    #[test]
    fn what_an_earlier_sync_left_was_not_received_now() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        let files: &[FakeFile] = &[("manifest.yaml", b"title: C", 0o644)];
        let src = Resumed(FakeSource::new("r1", &[("celeste", files)]));
        let mut last = Progress::default();
        sync(&src, &p, None, &mut |now| last = now.clone()).unwrap();
        assert_eq!((last.bytes_done, last.received), (8, 4));
    }

    #[test]
    fn sync_stages_every_file_and_writes_staged_json() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        let src = FakeSource::new(
            "r1",
            &[(
                "celeste",
                &[
                    ("manifest.yaml", b"title: C", 0o644),
                    ("build/game", b"#!/bin/sh", 0o755),
                    ("copy-of-manifest.yaml", b"title: C", 0o600),
                ],
            )],
        );
        let mut last = (0, 0);
        let out = sync(&src, &p, None, &mut |p| {
            last = (p.bytes_done, p.bytes_total)
        })
        .unwrap();
        assert!(
            matches!(out, SyncOutcome::Staged { ref revision, packages: 1, .. } if revision == "r1")
        );
        // The duplicate blob is downloaded once.
        assert_eq!(src.fetched.borrow().len(), 2);
        assert_eq!(last.0, last.1);

        let root = p.staged_pkg("celeste");
        assert_eq!(
            std::fs::read(root.join("build/game")).unwrap(),
            b"#!/bin/sh"
        );
        let mode = |rel: &str| {
            std::fs::metadata(root.join(rel))
                .unwrap()
                .permissions()
                .mode()
                & 0o777
        };
        assert_eq!(mode("build/game"), 0o755);
        assert_eq!(mode("copy-of-manifest.yaml"), 0o600);
        assert_eq!(mode("manifest.yaml"), 0o644);

        let staged: StagedDeployment = read_json(&p.staged_json()).unwrap().unwrap();
        assert_eq!(staged.deployment.revision, "r1");
        assert_eq!(staged.staged_packages, vec!["celeste"]);
        // Nothing in games/ besides the hidden staging dir.
        let live: Vec<_> = std::fs::read_dir(&p.games)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(live, vec![".remote-staging"]);

        // Second sync: the fake answers 304 to the staged revision.
        assert_eq!(
            sync(&src, &p, None, &mut |_| {}).unwrap(),
            SyncOutcome::Unchanged
        );
    }

    #[test]
    fn sync_rejects_a_corrupt_blob_and_recovers_on_retry() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        let src = FakeSource::new("r1", &[("g", &[("manifest.yaml", b"abc", 0o644)])]);
        *src.corrupt.borrow_mut() = Some(sha(b"abc"));
        let err = sync(&src, &p, None, &mut |_| {}).unwrap_err();
        assert!(err.contains("verification"), "{err}");
        assert!(!p.staged_json().exists());

        sync(&src, &p, None, &mut |_| {}).unwrap();
        assert!(p.staged_json().exists());
    }

    #[test]
    fn sync_reuses_unchanged_files_from_the_applied_package() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        let big = vec![7u8; COPY_BELOW as usize + 1];
        let v1 = FakeSource::new(
            "r1",
            &[(
                "g",
                &[("manifest.yaml", b"v1", 0o644), ("data.bin", &big, 0o644)],
            )],
        );
        // Pretend r1 is applied: live files + applied.json record.
        let live = p.live_pkg("g");
        std::fs::create_dir_all(&live).unwrap();
        std::fs::write(live.join("manifest.yaml"), b"v1").unwrap();
        std::fs::write(live.join("data.bin"), &big).unwrap();
        std::fs::set_permissions(
            live.join("data.bin"),
            std::fs::Permissions::from_mode(0o644),
        )
        .unwrap();
        let applied = AppliedDeployment {
            revision: "r1".into(),
            generated_at: None,
            applied_at: now_iso(),
            categories: vec![],
            games: v1.dep.games.clone(),
            rejected: vec![],
            previews: vec![],
        };

        let v2 = FakeSource::new(
            "r2",
            &[(
                "g",
                &[("manifest.yaml", b"v2", 0o644), ("data.bin", &big, 0o644)],
            )],
        );
        sync(&v2, &p, Some(&applied), &mut |_| {}).unwrap();
        assert_eq!(
            *v2.fetched.borrow(),
            vec![sha(b"v2")],
            "data.bin must be reused"
        );
        let staged_data = p.staged_pkg("g").join("data.bin");
        assert_eq!(std::fs::read(&staged_data).unwrap(), big);
        // Takes no space twice: the same blocks, or the same file.
        if !shares_blocks(&p.games) {
            assert_eq!(ino(&staged_data), ino(&live.join("data.bin")));
        }
    }

    fn ino(path: &Path) -> u64 {
        std::fs::metadata(path).unwrap().ino()
    }

    fn applied(dep: &Deployment) -> AppliedDeployment {
        AppliedDeployment {
            revision: dep.revision.clone(),
            generated_at: None,
            applied_at: now_iso(),
            categories: vec![],
            games: dep.games.clone(),
            rejected: vec![],
            previews: vec![],
        }
    }

    // A game that writes to a file it came with would change it for another
    // package too, or in the version that waits to replace this one.
    #[test]
    fn a_file_is_shared_with_no_other_package_and_a_small_one_with_none() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        let big = vec![7u8; COPY_BELOW as usize + 1];
        let settings: FakeFile = ("settings.ini", b"volume=9", 0o644);
        let v1 = FakeSource::new("r1", &[("g", &[settings, ("data.bin", &big, 0o644)])]);
        let live = p.live_pkg("g");
        std::fs::create_dir_all(&live).unwrap();
        for (path, data) in [("settings.ini", &b"volume=9"[..]), ("data.bin", &big)] {
            std::fs::write(live.join(path), data).unwrap();
            set_mode(&live.join(path), 0o644).unwrap();
        }

        // The next version of the game, and a preview with the same files.
        let v2 = FakeSource::new(
            "r2",
            &[
                ("a.preview", &[settings, ("data.bin", &big, 0o644)]),
                ("g", &[settings, ("new.txt", b"2", 0o644)]),
            ],
        );
        sync(&v2, &p, Some(&applied(&v1.dep)), &mut |_| {}).unwrap();
        assert_eq!(*v2.fetched.borrow(), vec![sha(b"2")], "the rest is here");
        std::fs::write(live.join("settings.ini"), "volume=0").unwrap();
        for id in ["a.preview", "g"] {
            let staged = p.staged_pkg(id).join("settings.ini");
            assert_eq!(std::fs::read(staged).unwrap(), b"volume=9", "{id}");
        }
        let preview = p.staged_pkg("a.preview").join("data.bin");
        assert_eq!(std::fs::read(&preview).unwrap(), big);
        assert_ne!(ino(&preview), ino(&live.join("data.bin")));
    }

    #[test]
    fn a_deployment_that_does_not_fit_is_not_downloaded() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        let src = FakeSource::new(
            "r1",
            &[
                ("g", &[("a", b"12345", 0o644), ("b", b"123", 0o644)]),
                ("h", &[("a", b"12345", 0o644)]),
            ],
        );
        // "12345" is needed twice; on btrfs and XFS that takes no space.
        std::fs::create_dir_all(&p.staging).unwrap();
        let needs = if shares_blocks(&p.staging) { 8 } else { 13 };
        let sync = |free: u64| sync_into(&src, &p, None, &mut |_| {}, &|| Some(free));

        let err = sync(RESERVE + needs - 1).unwrap_err();
        assert_eq!(
            err,
            "not enough disk space: the deployment needs 1 MB more, 1.1 GB are free and 1.1 GB \
             have to stay free"
        );
        assert!(src.fetched.borrow().is_empty());
        assert!(!p.staged_json().exists());
        sync(RESERVE + needs).unwrap();
        assert!(p.staged_json().exists());

        // What needs no space always gets through: it may make some.
        let empty = FakeSource::new("r2", &[]);
        sync_into(&empty, &p, None, &mut |_| {}, &|| Some(0)).unwrap();
        assert!(p.staged_json().exists());
    }

    #[test]
    fn only_what_is_missing_has_to_fit() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        let big = vec![7u8; COPY_BELOW as usize + 1];
        let v1 = FakeSource::new("r1", &[("g", &[("data.bin", &big, 0o644)])]);
        std::fs::create_dir_all(p.live_pkg("g")).unwrap();
        std::fs::write(p.live_pkg("g").join("data.bin"), &big).unwrap();
        let v2 = FakeSource::new(
            "r2",
            &[(
                "g",
                &[
                    ("data.bin", &big, 0o644),
                    ("half.bin", b"123456", 0o644),
                    ("new.bin", b"1234", 0o644),
                ],
            )],
        );
        // Downloaded earlier: a whole file, and a part of another one.
        std::fs::create_dir_all(p.staged_pkg("g")).unwrap();
        std::fs::write(p.staged_pkg("g").join("new.bin"), "1234").unwrap();
        std::fs::create_dir_all(p.downloads_dir()).unwrap();
        let part = p.downloads_dir().join(format!("{}.part", sha(b"123456")));
        std::fs::write(&part, "1234").unwrap();
        let stale = p.downloads_dir().join(format!("{}.part", sha(b"gone")));
        std::fs::write(&stale, "a game that was taken out again").unwrap();

        let sync = |free: u64| {
            let free = || {
                assert!(!stale.exists(), "nobody needs it, so it has to go first");
                Some(free)
            };
            sync_into(&v2, &p, Some(&applied(&v1.dep)), &mut |_| {}, &free)
        };
        assert!(sync(RESERVE + 1).is_err());
        assert!(part.exists(), "kept for the next try");
        sync(RESERVE + 2).unwrap();
        assert_eq!(*v2.fetched.borrow(), vec![sha(b"123456")]);
        assert!(!p.downloads_dir().exists());
    }

    #[test]
    fn a_repair_has_to_fit_as_well() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        let big = vec![7u8; COPY_BELOW as usize + 1];
        let twin: FakeFile = ("twin.bin", &big, 0o644);
        let files: &[FakeFile] = &[("data.bin", &big, 0o644), twin, ("new.bin", b"123", 0o644)];
        let v1 = FakeSource::new("r1", &[("g", files)]);
        std::fs::create_dir_all(p.live_pkg("g")).unwrap();
        std::fs::write(p.live_pkg("g").join("data.bin"), &big).unwrap();

        // The twin is a copy, never a link; on btrfs and XFS it takes no space.
        std::fs::create_dir_all(&p.staging).unwrap();
        let copy = if shares_blocks(&p.staging) {
            0
        } else {
            big.len() as u64
        };
        let sync = |free: u64| {
            let applied = applied(&v1.dep);
            sync_into(&v1, &p, Some(&applied), &mut |_| {}, &|| Some(free))
        };
        let err = sync(RESERVE + copy + 2).unwrap_err();
        assert!(err.contains("not enough disk space"), "{err}");
        assert!(v1.fetched.borrow().is_empty());
        sync(RESERVE + copy + 3).unwrap();
        assert_eq!(*v1.fetched.borrow(), vec![sha(b"123")]);
    }

    // The disk may fill up while a deployment is downloaded, too.
    #[test]
    fn a_failed_sync_does_not_keep_the_disk_full() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        let src = FakeSource::new(
            "r1",
            &[("g", &[("a", b"12345", 0o644), ("b", b"123", 0o644)])],
        );
        let free = std::cell::Cell::new(RESERVE + 100);
        let sync = || sync_into(&src, &p, None, &mut |_| {}, &|| Some(free.get()));

        // Enough space, but the second file arrives broken.
        *src.corrupt.borrow_mut() = Some(sha(b"123"));
        sync().unwrap_err();
        assert!(p.staged_pkg("g").join("a").exists(), "kept to go on from");

        // Something else needed the space meanwhile.
        free.set(RESERVE);
        let err = sync().unwrap_err();
        assert!(err.contains("not enough disk space"), "{err}");
        assert_eq!(src.fetched.borrow().len(), 2);
        assert!(p.staged_pkg("g").exists());
        free.set(RESERVE - 1);
        sync().unwrap_err();
        assert!(!p.staging.exists());
    }

    // Older launchers linked the same file into two packages.
    #[test]
    fn a_file_two_packages_share_already_is_copied() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        let big = vec![7u8; COPY_BELOW as usize + 1];
        let data: FakeFile = ("data.bin", &big, 0o644);
        let v1 = FakeSource::new("r1", &[("g", &[data]), ("other", &[data])]);
        for id in ["g", "other"] {
            std::fs::create_dir_all(p.live_pkg(id)).unwrap();
        }
        let (live, other) = (
            p.live_pkg("g").join("data.bin"),
            p.live_pkg("other").join("data.bin"),
        );
        std::fs::write(&live, &big).unwrap();
        set_mode(&live, 0o644).unwrap();
        std::fs::hard_link(&live, &other).unwrap();

        let mut v2 = FakeSource::new("r2", &[("g", &[data, ("new.txt", b"2", 0o644)])]);
        v2.dep.games.push(v1.dep.games[1].clone());
        sync(&v2, &p, Some(&applied(&v1.dep)), &mut |_| {}).unwrap();
        let staged = p.staged_pkg("g").join("data.bin");
        assert_eq!(std::fs::read(&staged).unwrap(), big);
        assert_ne!(ino(&staged), ino(&other));
    }

    #[test]
    fn sync_skips_unchanged_and_hand_installed_packages() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        let v1 = FakeSource::new("r1", &[("managed", &[("manifest.yaml", b"m", 0o644)])]);
        install(&p, "managed", b"m");
        install(&p, "local", b"by hand");
        let applied = AppliedDeployment {
            revision: "r1".into(),
            generated_at: None,
            applied_at: now_iso(),
            categories: vec![],
            games: v1.dep.games.clone(),
            rejected: vec![],
            previews: vec![],
        };
        let mut v2 = FakeSource::new("r2", &[("local", &[("manifest.yaml", b"l", 0o644)])]);
        v2.dep.games.insert(0, v1.dep.games[0].clone());

        let out = sync(&v2, &p, Some(&applied), &mut |_| {}).unwrap();
        assert!(
            matches!(out, SyncOutcome::Staged { packages: 0, .. }),
            "{out:?}"
        );
        assert!(v2.fetched.borrow().is_empty());
        let staged: StagedDeployment = read_json(&p.staged_json()).unwrap().unwrap();
        assert!(staged.staged_packages.is_empty());
    }

    #[test]
    fn sync_back_to_the_applied_revision_discards_staging() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        let r2 = FakeSource::new("r2", &[("g", &[("manifest.yaml", b"2", 0o644)])]);
        sync(&r2, &p, None, &mut |_| {}).unwrap();
        assert!(p.staged_json().exists());

        let r1 = FakeSource::new("r1", &[("g", &[("manifest.yaml", b"1", 0o644)])]);
        install(&p, "g", b"1");
        let applied = AppliedDeployment {
            revision: "r1".into(),
            generated_at: None,
            applied_at: now_iso(),
            categories: vec![],
            games: r1.dep.games.clone(),
            rejected: vec![],
            previews: vec![],
        };
        assert_eq!(
            sync(&r1, &p, Some(&applied), &mut |_| {}).unwrap(),
            SyncOutcome::UpToDate
        );
        assert!(!p.staged_json().exists());
        assert!(!p.staging.exists());
    }

    #[test]
    fn not_modified_after_a_failed_sync_discards_the_partial_staging() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        let r2 = FakeSource::new("r2", &[("g", &[("manifest.yaml", b"2", 0o644)])]);
        *r2.corrupt.borrow_mut() = Some(sha(b"2"));
        sync(&r2, &p, None, &mut |_| {}).unwrap_err();
        assert!(!p.staged_json().exists());
        assert!(p.pkgs_dir().exists());

        let r1 = FakeSource::new("r1", &[("g", &[("manifest.yaml", b"1", 0o644)])]);
        install(&p, "g", b"1");
        let applied = AppliedDeployment {
            revision: "r1".into(),
            generated_at: None,
            applied_at: now_iso(),
            categories: vec![],
            games: r1.dep.games.clone(),
            rejected: vec![],
            previews: vec![],
        };
        assert_eq!(
            sync(&r1, &p, Some(&applied), &mut |_| {}).unwrap(),
            SyncOutcome::Unchanged
        );
        assert!(!p.staging.exists());
    }

    #[test]
    fn sync_refuses_to_run_while_an_apply_journal_exists() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        std::fs::create_dir_all(&p.dir).unwrap();
        std::fs::write(p.journal_json(), "{}").unwrap();
        let src = FakeSource::new("r1", &[("g", &[("manifest.yaml", b"x", 0o644)])]);
        let err = sync(&src, &p, None, &mut |_| {}).unwrap_err();
        assert!(err.contains("did not finish"), "{err}");
        assert!(!p.staging.exists());
    }

    #[test]
    fn restaging_prunes_stray_files_and_fixes_file_dir_conflicts() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = paths(&dir);
        let r1 = FakeSource::new(
            "r1",
            &[("g", &[("a", b"file-a", 0o644), ("old.txt", b"old", 0o644)])],
        );
        sync(&r1, &p, None, &mut |_| {}).unwrap();
        let r2 = FakeSource::new("r2", &[("g", &[("a/b", b"nested", 0o644)])]);
        sync(&r2, &p, None, &mut |_| {}).unwrap();
        let root = p.staged_pkg("g");
        assert_eq!(std::fs::read(root.join("a/b")).unwrap(), b"nested");
        assert!(!root.join("old.txt").exists());
    }
}
