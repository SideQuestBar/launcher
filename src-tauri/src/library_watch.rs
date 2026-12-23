// SPDX-License-Identifier: GPL-3.0-or-later
//! Reloads the library when packages change in the games folder: a package
//! copied in or deleted by hand, `side-launcher-cli install`, a manifest or
//! a cover edited in place.
//!
//! inotify watches the games folder, each package folder and its
//! `screenshots/` and `launch/` folders - not whole package trees, which can
//! hold tens of thousands of game files. Inside a package folder only what
//! the loader reads counts (folders, the manifest, Markdown, images, and a
//! program that wasn't there yet), so a running game writing logs or saves
//! next to its executable never causes a reload. Hidden entries (remote
//! management's `.remote-staging` and its temporary folders) are ignored. A
//! reload waits until events stop for [`QUIET`], so a package being copied is
//! scanned once it is complete.

use crate::library::LibraryStore;
use crate::types::Launcher;
use inotify::{EventMask, Inotify, WatchDescriptor, WatchMask};
use std::collections::HashMap;
use std::os::fd::AsRawFd;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long the folder must stay still before a reload.
const QUIET: Duration = Duration::from_millis(1500);
/// A reload happens at the latest this long after the first change, even
/// while changes keep coming.
const MAX_DELAY: Duration = Duration::from_secs(10);
/// How often the thread looks at the shutdown flag.
const POLL: Duration = Duration::from_secs(1);

/// What a watch descriptor watches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Watched {
    /// The games folder.
    Root,
    /// A package folder.
    Package,
    /// A package's `screenshots/` or `launch/` folder.
    Artwork,
}

const ARTWORK_DIRS: &[&str] = &["screenshots", "launch"];
const PACKAGE_FILE_EXTENSIONS: &[&str] = &["yaml", "yml", "md", "jpg", "jpeg", "png", "webp"];

/// Whether an event about `name` in a `kind` folder can change the library.
fn relevant(kind: Watched, name: Option<&str>, is_dir: bool) -> bool {
    let Some(name) = name else {
        // About the watched folder itself (deleted, moved).
        return true;
    };
    if name.starts_with('.') {
        return false;
    }
    match kind {
        Watched::Root | Watched::Artwork => true,
        Watched::Package => {
            is_dir
                || Path::new(name)
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| {
                        PACKAGE_FILE_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str())
                    })
        }
    }
}

/// Whether a launch option names a program `name` that its package doesn't
/// have: it is looked up on `$PATH`, unless the file is still being copied.
fn awaited(store: &LibraryStore, name: &str) -> bool {
    store
        .snapshot()
        .games
        .iter()
        .flat_map(|g| &g.launch_options)
        .any(|o| matches!(&o.launcher, Launcher::Executable { path, .. } if path == name))
}

fn mask() -> WatchMask {
    WatchMask::CREATE
        | WatchMask::DELETE
        | WatchMask::MOVED_FROM
        | WatchMask::MOVED_TO
        | WatchMask::CLOSE_WRITE
        | WatchMask::DELETE_SELF
        | WatchMask::MOVE_SELF
}

/// Watches `games_dir` and the packages in it as they are now.
fn watch(games_dir: &Path) -> std::io::Result<(Inotify, HashMap<WatchDescriptor, Watched>)> {
    let inotify = Inotify::init()?;
    let mut watched = HashMap::new();
    watched.insert(inotify.watches().add(games_dir, mask())?, Watched::Root);
    let packages = std::fs::read_dir(games_dir)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .filter(|p| {
            !p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with('.'))
        });
    let mut failed = 0usize;
    for package in packages {
        let mut add = |path: &Path, kind| match inotify.watches().add(path, mask()) {
            Ok(wd) => {
                watched.insert(wd, kind);
            }
            Err(_) => failed += 1,
        };
        add(&package, Watched::Package);
        for dir in ARTWORK_DIRS {
            let artwork = package.join(dir);
            if artwork.is_dir() {
                add(&artwork, Watched::Artwork);
            }
        }
    }
    if failed > 0 {
        log::warn!(
            "library: {failed} package folder(s) not watched (fs.inotify.max_user_watches?) - \
             their changes show after a restart"
        );
    }
    Ok((inotify, watched))
}

/// Waits up to `timeout` for `inotify` to have events.
fn wait_readable(inotify: &Inotify, timeout: Duration) -> bool {
    let mut fd = libc::pollfd {
        fd: inotify.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let ms = libc::c_int::try_from(timeout.as_millis()).unwrap_or(libc::c_int::MAX);
    // SAFETY: one valid pollfd for the duration of the call.
    unsafe { libc::poll(&mut fd, 1, ms) > 0 }
}

/// Starts the `library-watch` thread.
pub fn spawn(store: Arc<LibraryStore>, shutdown: Arc<AtomicBool>) {
    let spawned = std::thread::Builder::new()
        .name("library-watch".into())
        .spawn(move || run(&store, &shutdown));
    if let Err(e) = spawned {
        log::warn!("library: cannot watch the games folder ({e}) - new games show after a restart");
    }
}

fn run(store: &LibraryStore, shutdown: &AtomicBool) {
    let games_dir = store.games_dir().to_path_buf();
    let (mut inotify, mut watched) = match watch(&games_dir) {
        Ok(w) => w,
        Err(e) => {
            log::warn!(
                "library: cannot watch {} ({e}) - new games show after a restart",
                games_dir.display()
            );
            return;
        }
    };
    log::info!(
        "library: watching {} for package changes",
        games_dir.display()
    );
    let mut buffer = [0u8; 4096];
    // (first change, last change) not yet reloaded.
    let mut pending: Option<(Instant, Instant)> = None;
    while !shutdown.load(Ordering::Relaxed) {
        let timeout = match pending {
            Some((first, last)) => (last + QUIET)
                .min(first + MAX_DELAY)
                .saturating_duration_since(Instant::now())
                .min(POLL),
            None => POLL,
        };
        if wait_readable(&inotify, timeout) {
            let mut changed = false;
            match inotify.read_events(&mut buffer) {
                Ok(events) => {
                    for event in events {
                        let name = event.name.and_then(|n| n.to_str());
                        changed |= event.mask.contains(EventMask::Q_OVERFLOW)
                            || watched.get(&event.wd).is_some_and(|kind| {
                                relevant(*kind, name, event.mask.contains(EventMask::ISDIR))
                            })
                            || name.is_some_and(|n| awaited(store, n));
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => log::warn!("library: reading folder changes failed: {e}"),
            }
            if changed {
                let now = Instant::now();
                pending = Some(pending.map_or((now, now), |(first, _)| (first, now)));
            }
        }
        let Some((first, last)) = pending else {
            continue;
        };
        let now = Instant::now();
        if now < last + QUIET && now < first + MAX_DELAY {
            continue;
        }
        pending = None;
        // Watch the folders as they are now before scanning them, so a change
        // made during the scan is seen too.
        match watch(&games_dir) {
            Ok((i, w)) => (inotify, watched) = (i, w),
            Err(e) => log::warn!("library: cannot watch {} again: {e}", games_dir.display()),
        }
        store.reload();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_the_loader_reads_counts() {
        use Watched::*;
        assert!(relevant(Root, Some("celeste"), true));
        assert!(
            relevant(Root, None, false),
            "the games folder itself went away"
        );
        assert!(!relevant(Root, Some(".remote-staging"), true));
        assert!(!relevant(Root, Some(".celeste.remote-tmp"), true));

        assert!(relevant(Package, Some("manifest.yaml"), false));
        assert!(relevant(Package, Some("help.md"), false));
        assert!(relevant(Package, Some("cover.JPG"), false));
        assert!(relevant(Package, Some("screenshots"), true));
        assert!(relevant(Package, Some("memory-cards"), true));
        assert!(!relevant(Package, Some("game.log"), false));
        assert!(!relevant(Package, Some("run.sh"), false));
        assert!(!relevant(Package, Some("save.dat"), false));
        assert!(!relevant(Package, Some(".manifest.yaml.swp"), false));

        assert!(relevant(Artwork, Some("1.png"), false));
        assert!(!relevant(Artwork, Some(".1.png.part"), false));
    }

    #[test]
    fn watches_the_packages_and_their_artwork_folders() {
        let dir = tempfile::TempDir::new().unwrap();
        std::fs::create_dir_all(dir.path().join("celeste/screenshots")).unwrap();
        std::fs::create_dir_all(dir.path().join("celeste/bin")).unwrap();
        std::fs::create_dir_all(dir.path().join("hades/launch")).unwrap();
        std::fs::create_dir_all(dir.path().join(".remote-staging/pkgs")).unwrap();
        let (_inotify, watched) = watch(dir.path()).unwrap();
        let count = |kind| watched.values().filter(|k| **k == kind).count();
        assert_eq!(count(Watched::Root), 1);
        assert_eq!(count(Watched::Package), 2);
        assert_eq!(count(Watched::Artwork), 2);
    }

    // Copied by hand, next to large files: the program can arrive long after
    // the manifest, and was then looked up on `$PATH` until a restart.
    #[test]
    fn a_program_that_arrives_after_its_manifest_is_used() {
        let dir = tempfile::TempDir::new().unwrap();
        let pkg = dir.path().join("neon-derby");
        std::fs::create_dir_all(&pkg).unwrap();
        std::fs::write(
            pkg.join("manifest.yaml"),
            "title: T\ndeveloper: D\nplayers: 1\nreleaseDate: 2020\nlaunchers:\n  \
             - type: executable\n    path: run.sh\n",
        )
        .unwrap();
        let store = LibraryStore::load(dir.path(), vec![], None);
        let program = || match &store.snapshot().games[0].launch_options[0].launcher {
            Launcher::Executable { path, .. } => path.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!(program(), "run.sh");
        let shutdown = Arc::new(AtomicBool::new(false));
        spawn(Arc::clone(&store), Arc::clone(&shutdown));
        std::thread::sleep(Duration::from_millis(200));

        let shipped = pkg.join("run.sh");
        std::fs::write(&shipped, "#!/bin/sh\n").unwrap();
        let deadline = Instant::now() + QUIET + Duration::from_secs(5);
        while program() == "run.sh" && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
        }
        shutdown.store(true, Ordering::Relaxed);
        assert_eq!(program(), shipped.to_string_lossy());
    }

    #[test]
    fn a_package_copied_in_is_loaded() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = LibraryStore::load(dir.path(), vec![], None);
        let shutdown = Arc::new(AtomicBool::new(false));
        spawn(Arc::clone(&store), Arc::clone(&shutdown));
        std::thread::sleep(Duration::from_millis(200));

        let pkg = dir.path().join("celeste");
        std::fs::create_dir_all(&pkg).unwrap();
        std::fs::write(
            pkg.join("manifest.yaml"),
            "title: Celeste\ndeveloper: D\nplayers: 1\nreleaseDate: 2018\nlaunchers:\n  \
             - type: steam\n    appId: 504230\n",
        )
        .unwrap();

        let deadline = Instant::now() + QUIET + Duration::from_secs(5);
        while store.snapshot().games.is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
        }
        shutdown.store(true, Ordering::Relaxed);
        assert_eq!(store.snapshot().games.len(), 1);
    }
}
