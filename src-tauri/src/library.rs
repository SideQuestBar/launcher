// SPDX-License-Identifier: GPL-3.0-or-later
//! The game library as the running launcher sees it, reloadable without a
//! restart.
//!
//! [`LibraryStore`] keeps the last scan of `games/`
//! ([`crate::games::load_library`]) together with what it was resolved
//! against: the configured categories, or the applied remote deployment's
//! categories and previews. [`LibraryStore::reload`] scans again when remote
//! management applied a deployment (`remote/mod.rs`) or packages changed on
//! disk ([`crate::library_watch`]), and tells the listeners only when
//! something they see changed: the frontend (`library_changed`), MQTT
//! discovery and the remote status report.

use crate::config::CategoryConfig;
use crate::games::{load_library, PackageReport};
use crate::types::{Category, Game};
use crate::util::lock_or_recover;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};

/// Tauri event telling the frontend to fetch the games and categories again.
pub const LIBRARY_CHANGED_EVENT: &str = "library_changed";

/// What an applied remote deployment decides about the library.
#[derive(Debug, Clone, Default)]
pub struct Deployment {
    pub categories: Vec<CategoryConfig>,
    /// Package ids that are previews ([`crate::remote::mark_previews`]).
    pub previews: Vec<String>,
}

/// One scan of the games folder.
#[derive(Debug, Default)]
pub struct LibrarySnapshot {
    /// Every valid package, sorted by id; previews flagged.
    pub games: Vec<Game>,
    pub categories: Vec<Category>,
    /// One entry per package folder scanned, for remote management.
    pub report: Vec<PackageReport>,
}

impl LibrarySnapshot {
    /// The games outside the previews: the ones MQTT and the players' saves
    /// know about.
    pub fn listed_games(&self) -> Vec<Game> {
        self.games.iter().filter(|g| !g.preview).cloned().collect()
    }

    /// Whether `other` differs in anything a listener sees. `Game` and
    /// `Category` compare by their wire form, which is all anyone sees.
    fn same_as(&self, other: &LibrarySnapshot) -> bool {
        self.report == other.report
            && serde_json::to_value(&self.games).ok() == serde_json::to_value(&other.games).ok()
            && serde_json::to_value(&self.categories).ok()
                == serde_json::to_value(&other.categories).ok()
    }
}

struct Source {
    configured: Vec<CategoryConfig>,
    deployment: Option<Deployment>,
}

type Listener = Box<dyn Fn(&LibrarySnapshot) + Send + Sync>;

pub struct LibraryStore {
    games_dir: PathBuf,
    source: Mutex<Source>,
    current: RwLock<Arc<LibrarySnapshot>>,
    /// One scan at a time; held by remote management while it swaps packages.
    scanning: Mutex<()>,
    listeners: Mutex<Vec<Listener>>,
}

impl LibraryStore {
    /// Scans `games_dir` for the first time.
    pub fn load(
        games_dir: &Path,
        configured: Vec<CategoryConfig>,
        deployment: Option<Deployment>,
    ) -> Arc<Self> {
        let source = Source {
            configured,
            deployment,
        };
        let first = scan(games_dir, &source);
        Arc::new(Self {
            games_dir: games_dir.to_path_buf(),
            source: Mutex::new(source),
            current: RwLock::new(Arc::new(first)),
            scanning: Mutex::new(()),
            listeners: Mutex::new(Vec::new()),
        })
    }

    pub fn games_dir(&self) -> &Path {
        &self.games_dir
    }

    pub fn snapshot(&self) -> Arc<LibrarySnapshot> {
        Arc::clone(&self.current.read().unwrap_or_else(|p| p.into_inner()))
    }

    /// Called after every change, on the thread that reloaded. Listeners must
    /// not block.
    pub fn on_change(&self, listener: impl Fn(&LibrarySnapshot) + Send + Sync + 'static) {
        lock_or_recover(&self.listeners).push(Box::new(listener));
    }

    /// The deployment remote management applied, `None` for `config.yaml`'s
    /// categories. Takes effect at the next [`Self::reload`].
    pub fn set_deployment(&self, deployment: Option<Deployment>) {
        lock_or_recover(&self.source).deployment = deployment;
    }

    /// Holds reloads off until the guard is dropped: packages are being
    /// swapped and a scan now would see half of them.
    pub fn hold(&self) -> MutexGuard<'_, ()> {
        lock_or_recover(&self.scanning)
    }

    /// Scans the games folder again. Returns whether anything changed (and
    /// the listeners were told).
    pub fn reload(&self) -> bool {
        let _scanning = lock_or_recover(&self.scanning);
        let next = {
            let source = lock_or_recover(&self.source);
            scan(&self.games_dir, &source)
        };
        let unchanged = next.same_as(&self.snapshot());
        let next = Arc::new(next);
        // Kept even then: a launch goes by more than the listeners see (the
        // save rules, a preset's folder).
        *self.current.write().unwrap_or_else(|p| p.into_inner()) = Arc::clone(&next);
        if unchanged {
            log::debug!("library: unchanged");
            return false;
        }
        log::info!(
            "library: reloaded ({} game(s), {} categor{})",
            next.games.len(),
            next.categories.len(),
            if next.categories.len() == 1 {
                "y"
            } else {
                "ies"
            }
        );
        for listener in lock_or_recover(&self.listeners).iter() {
            listener(&next);
        }
        true
    }
}

fn scan(games_dir: &Path, source: &Source) -> LibrarySnapshot {
    let (categories, previews) = match &source.deployment {
        Some(d) => (d.categories.as_slice(), d.previews.as_slice()),
        None => (source.configured.as_slice(), &[][..]),
    };
    let mut library = load_library(games_dir, categories);
    crate::remote::mark_previews(previews, &mut library.games);
    LibrarySnapshot {
        games: library.games,
        categories: library.categories,
        report: library.report,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn write_game(games: &Path, id: &str, title: &str) {
        let dir = games.join(id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("manifest.yaml"),
            format!(
                "title: {title}\ndeveloper: D\nplayers: 1\nreleaseDate: 2020\nlaunchers:\n  \
                 - type: steam\n    appId: 504230\n"
            ),
        )
        .unwrap();
    }

    fn ids(store: &LibraryStore) -> Vec<String> {
        store
            .snapshot()
            .games
            .iter()
            .map(|g| g.id.clone())
            .collect()
    }

    #[test]
    fn reload_picks_up_added_changed_and_removed_packages() {
        let dir = tempfile::TempDir::new().unwrap();
        write_game(dir.path(), "celeste", "Celeste");
        let store = LibraryStore::load(dir.path(), vec![], None);
        let told = Arc::new(AtomicUsize::new(0));
        {
            let told = Arc::clone(&told);
            store.on_change(move |_| {
                told.fetch_add(1, Ordering::SeqCst);
            });
        }
        assert_eq!(ids(&store), vec!["celeste"]);

        assert!(!store.reload(), "nothing changed");
        assert_eq!(told.load(Ordering::SeqCst), 0);

        write_game(dir.path(), "hades", "Hades");
        assert!(store.reload());
        assert_eq!(ids(&store), vec!["celeste", "hades"]);

        write_game(dir.path(), "hades", "Hades II");
        assert!(store.reload());
        assert_eq!(store.snapshot().games[1].title, "Hades II");

        std::fs::remove_dir_all(dir.path().join("celeste")).unwrap();
        assert!(store.reload());
        assert_eq!(ids(&store), vec!["hades"]);
        assert_eq!(told.load(Ordering::SeqCst), 3);
    }

    // The frontend never sees the save rules, but the next launch goes by them.
    #[test]
    fn changed_save_rules_count_right_away_without_telling_anybody() {
        let dir = tempfile::TempDir::new().unwrap();
        let write = |folder: &str, rule: &str, preset: &str| {
            let game = dir.path().join("neon");
            std::fs::create_dir_all(game.join(preset)).unwrap();
            let manifest = format!(
                "title: Neon\ndeveloper: D\nplayers: 1\nreleaseDate: 2020\n\
                 saves:\n  folder: {folder}\n  files: ['{rule}']\n\
                 launchers:\n  - type: steam\n    appId: 504230\n    label: All\n    \
                 description: All levels\n    preset: {preset}\n"
            );
            std::fs::write(game.join("manifest.yaml"), manifest).unwrap();
        };
        write("~/.config/Neon", "*.sav", "presets/all");
        let store = LibraryStore::load(dir.path(), vec![], None);
        store.on_change(|_| panic!("nothing they can see changed"));

        write("~/.local/share/Neon", "Saves/", "presets/complete");
        assert!(!store.reload());
        let game = &store.snapshot().games[0];
        let rules = game.saves.as_ref().unwrap();
        assert_eq!(rules.folder, "~/.local/share/Neon");
        assert_eq!(rules.files, ["Saves/"]);
        assert_eq!(
            game.launch_options[0].save,
            Some(crate::types::SaveStart::Preset(
                dir.path().join("neon/presets/complete")
            ))
        );
    }

    #[test]
    fn a_deployment_replaces_the_configured_categories_and_marks_previews() {
        let dir = tempfile::TempDir::new().unwrap();
        write_game(dir.path(), "celeste", "Celeste");
        write_game(dir.path(), "ico.preview", "Ico");
        let local = CategoryConfig {
            id: Some("local".into()),
            label: "Local".into(),
            games: vec!["celeste".into()],
            launch_options: Default::default(),
            launch_option_numbers: Default::default(),
        };
        let store = LibraryStore::load(dir.path(), vec![local], None);
        assert_eq!(store.snapshot().categories[0].id, "local");
        assert!(!store.snapshot().games[1].preview);

        store.set_deployment(Some(Deployment {
            categories: vec![CategoryConfig {
                id: Some("party".into()),
                label: "Party".into(),
                games: vec!["celeste".into()],
                launch_options: Default::default(),
                launch_option_numbers: Default::default(),
            }],
            previews: vec!["ico.preview".into()],
        }));
        assert!(store.reload());
        let now = store.snapshot();
        assert_eq!(now.categories[0].id, "party");
        assert!(now.games[1].preview);
        assert_eq!(
            now.listed_games()
                .iter()
                .map(|g| g.id.as_str())
                .collect::<Vec<_>>(),
            vec!["celeste"]
        );
    }

    #[test]
    fn a_held_store_reloads_after_the_hold() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = LibraryStore::load(dir.path(), vec![], None);
        let guard = store.hold();
        let reloading = {
            let store = Arc::clone(&store);
            std::thread::spawn(move || store.reload())
        };
        std::thread::sleep(std::time::Duration::from_millis(30));
        write_game(dir.path(), "celeste", "Celeste");
        drop(guard);
        assert!(reloading.join().unwrap());
        assert_eq!(ids(&store), vec!["celeste"]);
    }
}
