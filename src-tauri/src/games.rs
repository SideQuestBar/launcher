// SPDX-License-Identifier: GPL-3.0-or-later
//! Game library: every game is a self-contained package folder.
//!
//! ```text
//! games/
//!   <id>/                  folder name = game id
//!     manifest.yaml        required - metadata + launch options
//!     help.md              optional - per-game help (Markdown)
//!     cover.jpg            carousel tile
//!     background.jpg       full-screen backdrop
//!     logo.png             optional title art
//!     screenshots/1.jpg …  media viewer + idle slideshow
//!     launch/1.jpg …       one tile per launch option (1 = first option)
//! ```
//!
//! Images are discovered by file name, never referenced from the manifest.
//! The package format is documented for game developers in
//! `docs/game-packages.md`; keep that file and `scripts/import-game.ts`
//! (which validates packages before they are installed) in sync with the
//! rules enforced here.

use crate::config::{expand_tilde, CategoryConfig};
use crate::types::{Category, Game, LaunchOption, Launcher};
use serde::{Deserialize, Deserializer};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

pub const MANIFEST_FILE: &str = "manifest.yaml";
pub const HELP_FILE: &str = "help.md";

/// Accepted image extensions, in lookup preference order. `.jpg` is the
/// documented format; the others are tolerated so a package doesn't break
/// over a re-export.
const IMAGE_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "webp"];

/// Canonical `controllerLayout` keys. The frontend renders them in this
/// order with the matching button glyph.
pub const CONTROLLER_LAYOUT_KEYS: &[&str] = &[
    "a",
    "b",
    "x",
    "y",
    "lb",
    "rb",
    "lt",
    "rt",
    "leftStick",
    "rightStick",
    "leftStickPress",
    "rightStickPress",
    "dpad",
    "dpadUp",
    "dpadDown",
    "dpadLeft",
    "dpadRight",
    "view",
    "menu",
];

/// Friendlier spellings developers reach for, mapped onto the canonical key.
const CONTROLLER_LAYOUT_ALIASES: &[(&str, &str)] = &[
    ("start", "menu"),
    ("select", "view"),
    ("back", "view"),
    ("l3", "leftStickPress"),
    ("r3", "rightStickPress"),
];

const MANIFEST_KEYS: &[&str] = &[
    "title",
    "developer",
    "publisher",
    "players",
    "country",
    "releaseDate",
    "tags",
    "qrUrl",
    "qrLabel",
    "description",
    "launchers",
    "launcher",
    "controllerLayout",
];

/// Folder names that can't be game ids. Restricting ids to a URL- and
/// path-safe alphabet means asset URLs never need escaping and an id can
/// never smuggle a path separator into `game-asset://`.
pub fn is_valid_game_id(id: &str) -> bool {
    let mut chars = id.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphanumeric())
        && id.len() <= 64
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GameManifest {
    title: String,
    developer: String,
    #[serde(default)]
    publisher: Option<String>,
    #[serde(deserialize_with = "scalar_string")]
    players: String,
    #[serde(default, deserialize_with = "one_or_many")]
    country: Vec<String>,
    #[serde(deserialize_with = "scalar_string")]
    release_date: String,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    qr_url: Option<String>,
    #[serde(default)]
    qr_label: Option<String>,
    #[serde(default)]
    description: Option<Description>,
    #[serde(alias = "launcher")]
    launchers: Vec<LaunchOptionManifest>,
    #[serde(default)]
    controller_layout: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct LaunchOptionManifest {
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(flatten)]
    launcher: Launcher,
}

/// `description` is either one Markdown-ish block (paragraphs separated by
/// a blank line) or a list with one paragraph per entry.
#[derive(Deserialize)]
#[serde(untagged)]
enum Description {
    Text(String),
    Paragraphs(Vec<String>),
}

impl Description {
    fn into_paragraphs(self) -> Vec<String> {
        let raw = match self {
            Description::Text(text) => text
                .replace("\r\n", "\n")
                .split("\n\n")
                .map(String::from)
                .collect(),
            Description::Paragraphs(list) => list,
        };
        raw.iter()
            .map(|p| p.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|p| !p.is_empty())
            .collect()
    }
}

/// YAML happily turns `players: 2` or `releaseDate: 2018` into numbers;
/// both are display strings here.
fn scalar_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    use serde::de::Error;
    match serde_norway::Value::deserialize(d)? {
        serde_norway::Value::String(s) => Ok(s),
        serde_norway::Value::Number(n) => Ok(n.to_string()),
        other => Err(D::Error::custom(format!(
            "expected a string or number, got {other:?}"
        ))),
    }
}

/// `country: CA` and `country: [CA, US]` are both accepted.
fn one_or_many<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany {
        One(String),
        Many(Vec<String>),
    }
    Ok(match OneOrMany::deserialize(d)? {
        OneOrMany::One(s) => vec![s],
        OneOrMany::Many(v) => v,
    })
}

/// Result of loading a single package: the game plus non-fatal problems
/// worth telling the operator about.
#[derive(Debug)]
pub struct LoadedGame {
    pub game: Game,
    pub warnings: Vec<String>,
}

/// Loads `<dir>/manifest.yaml` and the package's conventional assets.
/// `Err` means the package is unusable and must be skipped.
pub fn load_game(dir: &Path) -> Result<LoadedGame, String> {
    let id = dir
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| format!("{}: folder name is not valid UTF-8", dir.display()))?
        .to_string();
    if !is_valid_game_id(&id) {
        return Err(format!(
            "'{id}': invalid folder name - game ids may only contain letters, digits, '-', '_' \
             and '.', must start with a letter or digit and be at most 64 characters"
        ));
    }

    let manifest_path = dir.join(MANIFEST_FILE);
    let content = std::fs::read_to_string(&manifest_path)
        .map_err(|e| format!("'{id}': cannot read {MANIFEST_FILE}: {e}"))?;
    let value: serde_norway::Value = serde_norway::from_str(&content)
        .map_err(|e| format!("'{id}': {MANIFEST_FILE} is not valid YAML: {e}"))?;

    let mut warnings = Vec::new();
    if let Some(map) = value.as_mapping() {
        for key in map.keys().filter_map(|k| k.as_str()) {
            if !MANIFEST_KEYS.contains(&key) {
                warnings.push(format!("unknown manifest key '{key}' (ignored)"));
            }
        }
    }
    let manifest: GameManifest = serde_norway::from_value(value)
        .map_err(|e| format!("'{id}': invalid {MANIFEST_FILE}: {e}"))?;

    if manifest.launchers.is_empty() {
        return Err(format!(
            "'{id}': {MANIFEST_FILE} must define at least one entry under `launchers`"
        ));
    }

    let files = list_files(dir);
    let image = |stem: &str| find_image(&files, stem).map(|name| asset_url(&id, &name));

    let launch_images = numbered_images(&dir.join("launch"));
    let option_count = manifest.launchers.len();
    for n in launch_images
        .keys()
        .filter(|n| **n == 0 || **n as usize > option_count)
    {
        warnings.push(format!(
            "launch/{n}.* does not match any launch option (there are {option_count})"
        ));
    }
    let launch_options = manifest
        .launchers
        .into_iter()
        .enumerate()
        .map(|(i, opt)| LaunchOption {
            label: non_blank(opt.label),
            description: non_blank(opt.description),
            image_url: launch_images
                .get(&(i as u32 + 1))
                .map(|name| asset_url(&id, &format!("launch/{name}"))),
            launcher: resolve_launcher_paths(opt.launcher, dir),
        })
        .collect();

    let screenshot_urls = numbered_images(&dir.join("screenshots"))
        .values()
        .map(|name| asset_url(&id, &format!("screenshots/{name}")))
        .collect();

    let (controller_layout, layout_warnings) =
        normalise_controller_layout(manifest.controller_layout);
    warnings.extend(layout_warnings);

    let help_md = match files.get(HELP_FILE) {
        Some(name) => match std::fs::read_to_string(dir.join(name)) {
            Ok(md) if !md.trim().is_empty() => Some(md),
            Ok(_) => None,
            Err(e) => {
                warnings.push(format!("cannot read {HELP_FILE}: {e}"));
                None
            }
        },
        None => None,
    };

    let cover_url = image("cover");
    if cover_url.is_none() {
        warnings.push("no cover image (cover.jpg) - the carousel will show a placeholder".into());
    }

    let game = Game {
        title: manifest.title,
        developer: manifest.developer,
        publisher: non_blank(manifest.publisher),
        players: manifest.players,
        country: manifest.country,
        release_date: manifest.release_date,
        cover_url,
        logo_url: image("logo"),
        background_url: image("background"),
        screenshot_urls,
        qr_url: non_blank(manifest.qr_url),
        qr_label: non_blank(manifest.qr_label),
        description: manifest
            .description
            .map(Description::into_paragraphs)
            .unwrap_or_default(),
        tags: manifest.tags,
        launch_options,
        controller_layout,
        help_md,
        id,
    };
    Ok(LoadedGame { game, warnings })
}

fn non_blank(s: Option<String>) -> Option<String> {
    s.filter(|s| !s.trim().is_empty())
}

fn asset_url(id: &str, relative: &str) -> String {
    // `games` is a placeholder authority: `game-asset://` resolves the path
    // part under the games directory (see `serve_app_data_file` in lib.rs).
    format!("game-asset://games/{id}/{relative}")
}

/// Regular files in `dir`, keyed by lower-cased name so `Cover.JPG` is
/// still found as the cover.
fn list_files(dir: &Path) -> HashMap<String, String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return HashMap::new();
    };
    entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file() || t.is_symlink()))
        .filter_map(|e| e.file_name().into_string().ok())
        .map(|name| (name.to_ascii_lowercase(), name))
        .collect()
}

fn find_image(files: &HashMap<String, String>, stem: &str) -> Option<String> {
    IMAGE_EXTENSIONS
        .iter()
        .find_map(|ext| files.get(&format!("{stem}.{ext}")).cloned())
}

/// `<n>.<ext>` images in `dir`, keyed (and therefore sorted) by `n`.
/// Anything else in the folder is ignored.
fn numbered_images(dir: &Path) -> BTreeMap<u32, String> {
    let mut out: BTreeMap<u32, String> = BTreeMap::new();
    for (lower, name) in list_files(dir) {
        let Some((stem, ext)) = lower.rsplit_once('.') else {
            continue;
        };
        if !IMAGE_EXTENSIONS.contains(&ext) {
            continue;
        }
        let Ok(n) = stem.parse::<u32>() else {
            continue;
        };
        // Two extensions for the same number: keep the preferred one.
        let rank = |file: &str| {
            let ext = file.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
            IMAGE_EXTENSIONS
                .iter()
                .position(|e| Some(*e) == ext.as_deref())
        };
        match out.get(&n) {
            Some(prev) if rank(prev.as_str()) <= rank(name.as_str()) => {}
            _ => {
                out.insert(n, name);
            }
        }
    }
    out
}

/// Splits known controls from typos, folding aliases (`start` → `menu`).
fn normalise_controller_layout(
    raw: BTreeMap<String, String>,
) -> (BTreeMap<String, String>, Vec<String>) {
    let mut layout = BTreeMap::new();
    let mut warnings = Vec::new();
    for (key, label) in raw {
        let canonical = CONTROLLER_LAYOUT_ALIASES
            .iter()
            .find(|(alias, _)| alias.eq_ignore_ascii_case(&key))
            .map(|(_, c)| *c)
            .or_else(|| {
                CONTROLLER_LAYOUT_KEYS
                    .iter()
                    .find(|k| k.eq_ignore_ascii_case(&key))
                    .copied()
            });
        match canonical {
            Some(k) if !label.trim().is_empty() => {
                layout.insert(k.to_string(), label.trim().to_string());
            }
            Some(_) => {}
            None => warnings.push(format!("unknown controllerLayout key '{key}' (ignored)")),
        }
    }
    (layout, warnings)
}

/// Makes manifest paths absolute. Files a package ships (`isoPath`,
/// `exe`, a relative executable `path`) are resolved against the package
/// folder; `~/` is expanded everywhere.
fn resolve_launcher_paths(launcher: Launcher, game_dir: &Path) -> Launcher {
    let in_package = |p: &str| -> String {
        let expanded = expand_tilde(p);
        if Path::new(&expanded).is_absolute() {
            expanded
        } else {
            game_dir.join(expanded).to_string_lossy().into_owned()
        }
    };
    match launcher {
        Launcher::Executable {
            path,
            args,
            working_dir,
        } => {
            let expanded = expand_tilde(&path);
            // A bare command name (`steam`, `retroarch`) is a $PATH lookup
            // unless the package actually ships a file by that name.
            let packaged = !Path::new(&expanded).is_absolute()
                && (expanded.contains('/') || game_dir.join(&expanded).exists());
            let (path, default_cwd) = if packaged {
                let abs = game_dir.join(&expanded);
                let parent = abs.parent().map(|p| p.to_string_lossy().into_owned());
                (abs.to_string_lossy().into_owned(), parent)
            } else {
                (expanded, None)
            };
            Launcher::Executable {
                path,
                args,
                working_dir: working_dir.map(|d| in_package(&d)).or(default_cwd),
            }
        }
        Launcher::Pcsx2 {
            iso_path,
            extra_args,
        } => Launcher::Pcsx2 {
            iso_path: in_package(&iso_path),
            extra_args,
        },
        Launcher::DuckStation {
            iso_path,
            extra_args,
        } => Launcher::DuckStation {
            iso_path: in_package(&iso_path),
            extra_args,
        },
        Launcher::Proton {
            exe,
            prefix,
            extra_env,
            extra_args,
        } => Launcher::Proton {
            exe: in_package(&exe),
            prefix,
            extra_env,
            extra_args,
        },
        steam @ Launcher::Steam { .. } => steam,
    }
}

/// `"Retro Classics!"` → `retro-classics`.
pub fn slugify(label: &str) -> String {
    let mut out = String::new();
    for c in label.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_string()
}

#[derive(Debug, Default)]
pub struct Library {
    /// Every valid package, sorted by id.
    pub games: Vec<Game>,
    pub categories: Vec<Category>,
}

/// Scans `games_dir` for packages and resolves the configured categories
/// against them. Broken packages and dangling category entries are logged
/// and skipped - one bad zip must not take the whole cabinet down.
pub fn load_library(games_dir: &Path, categories: &[CategoryConfig]) -> Library {
    let mut games = Vec::new();
    for dir in package_dirs(games_dir) {
        match load_game(&dir) {
            Ok(loaded) => {
                for w in &loaded.warnings {
                    log::warn!("game '{}': {w}", loaded.game.id);
                }
                games.push(loaded.game);
            }
            Err(e) => log::error!("skipping game package {e}"),
        }
    }
    games.sort_by(|a, b| a.id.cmp(&b.id));

    let categories = resolve_categories(categories, &games);
    if !categories.is_empty() {
        let listed: HashSet<&str> = categories
            .iter()
            .flat_map(|c| c.game_ids.iter().map(String::as_str))
            .collect();
        for g in games.iter().filter(|g| !listed.contains(g.id.as_str())) {
            log::warn!(
                "game '{}' is installed but not listed in any category - it won't appear in the carousel",
                g.id
            );
        }
    }
    log::info!(
        "Loaded {} game(s) and {} categor{} from {}",
        games.len(),
        categories.len(),
        if categories.len() == 1 { "y" } else { "ies" },
        games_dir.display()
    );
    Library { games, categories }
}

/// Sub-directories of `games_dir` that contain a manifest. Folders without
/// one (a half-copied package, a scratch dir) are skipped with a warning;
/// hidden folders are skipped silently.
fn package_dirs(games_dir: &Path) -> Vec<PathBuf> {
    let entries = match std::fs::read_dir(games_dir) {
        Ok(e) => e,
        Err(e) => {
            log::warn!("cannot read games directory {}: {e}", games_dir.display());
            return Vec::new();
        }
    };
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .filter(|p| {
            !p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with('.'))
        })
        .filter(|p| {
            let has_manifest = p.join(MANIFEST_FILE).is_file();
            if !has_manifest {
                log::warn!("ignoring {}: no {MANIFEST_FILE} inside", p.display());
            }
            has_manifest
        })
        .collect();
    dirs.sort();
    dirs
}

pub fn resolve_categories(configs: &[CategoryConfig], games: &[Game]) -> Vec<Category> {
    let known: HashSet<&str> = games.iter().map(|g| g.id.as_str()).collect();
    let mut seen_ids = HashSet::new();
    let mut out = Vec::new();
    for (i, cfg) in configs.iter().enumerate() {
        let id = cfg
            .id
            .clone()
            .filter(|id| !id.trim().is_empty())
            .unwrap_or_else(|| slugify(&cfg.label));
        let id = if id.is_empty() {
            format!("category-{}", i + 1)
        } else {
            id
        };
        if !seen_ids.insert(id.clone()) {
            log::warn!(
                "category '{}': duplicate id '{id}' - skipped (set a unique `id`)",
                cfg.label
            );
            continue;
        }
        let mut game_ids = Vec::new();
        for gid in &cfg.games {
            if !known.contains(gid.as_str()) {
                log::warn!("category '{id}': game '{gid}' is not installed - skipped");
            } else if game_ids.contains(gid) {
                log::warn!("category '{id}': game '{gid}' is listed twice");
            } else {
                game_ids.push(gid.clone());
            }
        }
        out.push(Category {
            id,
            label: cfg.label.clone(),
            game_ids,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    const MINIMAL: &str = r#"
title: Celeste
developer: Maddy Makes Games
players: 1
country: CA
releaseDate: 2018
launchers:
  - type: steam
    appId: 504230
"#;

    fn package(root: &TempDir, id: &str, manifest: &str) -> PathBuf {
        let dir = root.path().join(id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(MANIFEST_FILE), manifest).unwrap();
        dir
    }

    fn touch(dir: &Path, rel: &str) {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b"x").unwrap();
    }

    fn category(id: Option<&str>, label: &str, games: &[&str]) -> CategoryConfig {
        CategoryConfig {
            id: id.map(String::from),
            label: label.into(),
            games: games.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn minimal_manifest_loads_with_scalar_coercion() {
        let root = TempDir::new().unwrap();
        let dir = package(&root, "celeste", MINIMAL);
        let g = load_game(&dir).unwrap().game;
        assert_eq!(g.id, "celeste");
        assert_eq!(g.players, "1");
        assert_eq!(g.release_date, "2018");
        assert_eq!(g.country, vec!["CA"]);
        assert_eq!(g.launch_options.len(), 1);
        assert_eq!(
            g.launch_options[0].launcher,
            Launcher::Steam { app_id: 504230 }
        );
        assert!(g.description.is_empty());
        assert!(g.controller_layout.is_empty());
        assert_eq!(g.help_md, None);
    }

    #[test]
    fn country_accepts_a_list() {
        let root = TempDir::new().unwrap();
        let dir = package(
            &root,
            "g",
            &MINIMAL.replace("country: CA", "country: [HU, AT]"),
        );
        assert_eq!(load_game(&dir).unwrap().game.country, vec!["HU", "AT"]);
    }

    #[test]
    fn description_block_splits_on_blank_lines_and_unwraps_lines() {
        let root = TempDir::new().unwrap();
        let manifest = format!(
            "{MINIMAL}description: |\n  First line\n  continues here.\n\n  Second paragraph.\n"
        );
        let dir = package(&root, "g", &manifest);
        assert_eq!(
            load_game(&dir).unwrap().game.description,
            vec!["First line continues here.", "Second paragraph."]
        );
    }

    #[test]
    fn description_list_is_one_paragraph_per_entry() {
        let root = TempDir::new().unwrap();
        let manifest = format!("{MINIMAL}description:\n  - One.\n  - Two.\n");
        let dir = package(&root, "g", &manifest);
        assert_eq!(
            load_game(&dir).unwrap().game.description,
            vec!["One.", "Two."]
        );
    }

    #[test]
    fn assets_are_discovered_by_convention() {
        let root = TempDir::new().unwrap();
        let dir = package(&root, "celeste", MINIMAL);
        touch(&dir, "Cover.JPG");
        touch(&dir, "background.jpg");
        touch(&dir, "logo.png");
        touch(&dir, "screenshots/2.jpg");
        touch(&dir, "screenshots/10.jpg");
        touch(&dir, "screenshots/1.png");
        touch(&dir, "screenshots/notes.txt");
        touch(&dir, "screenshots/title.jpg");
        let g = load_game(&dir).unwrap().game;
        assert_eq!(
            g.cover_url.as_deref(),
            Some("game-asset://games/celeste/Cover.JPG")
        );
        assert_eq!(
            g.background_url.as_deref(),
            Some("game-asset://games/celeste/background.jpg")
        );
        assert_eq!(
            g.logo_url.as_deref(),
            Some("game-asset://games/celeste/logo.png")
        );
        // Numeric, not lexicographic, order.
        assert_eq!(
            g.screenshot_urls,
            vec![
                "game-asset://games/celeste/screenshots/1.png",
                "game-asset://games/celeste/screenshots/2.jpg",
                "game-asset://games/celeste/screenshots/10.jpg",
            ]
        );
    }

    #[test]
    fn missing_cover_is_a_warning_not_an_error() {
        let root = TempDir::new().unwrap();
        let dir = package(&root, "g", MINIMAL);
        let loaded = load_game(&dir).unwrap();
        assert!(loaded.game.cover_url.is_none());
        assert!(loaded.warnings.iter().any(|w| w.contains("cover")));
    }

    #[test]
    fn launch_images_map_onto_options_by_position() {
        let root = TempDir::new().unwrap();
        let manifest = r#"
title: T
developer: D
players: "1-4"
releaseDate: "2024"
launchers:
  - label: Story
    description: Campaign
    type: executable
    path: /usr/bin/true
  - label: Versus
    type: executable
    path: /usr/bin/true
    args: [--versus]
"#;
        let dir = package(&root, "multi", manifest);
        touch(&dir, "launch/2.jpg");
        touch(&dir, "launch/3.jpg");
        let loaded = load_game(&dir).unwrap();
        let opts = &loaded.game.launch_options;
        assert_eq!(opts.len(), 2);
        assert_eq!(opts[0].label.as_deref(), Some("Story"));
        assert_eq!(opts[0].description.as_deref(), Some("Campaign"));
        assert_eq!(opts[0].image_url, None);
        assert_eq!(
            opts[1].image_url.as_deref(),
            Some("game-asset://games/multi/launch/2.jpg")
        );
        assert!(loaded.warnings.iter().any(|w| w.contains("launch/3")));
    }

    #[test]
    fn legacy_singular_launcher_key_is_accepted_as_a_list() {
        let root = TempDir::new().unwrap();
        let dir = package(&root, "g", &MINIMAL.replace("launchers:", "launcher:"));
        assert_eq!(load_game(&dir).unwrap().game.launch_options.len(), 1);
    }

    #[test]
    fn package_without_launchers_is_rejected() {
        let root = TempDir::new().unwrap();
        let manifest = "title: T\ndeveloper: D\nplayers: 1\nreleaseDate: 2020\nlaunchers: []\n";
        let dir = package(&root, "g", manifest);
        let err = load_game(&dir).unwrap_err();
        assert!(err.contains("at least one"), "{err}");
    }

    #[test]
    fn missing_required_field_is_rejected() {
        let root = TempDir::new().unwrap();
        let dir = package(
            &root,
            "g",
            &MINIMAL.replace("developer: Maddy Makes Games\n", ""),
        );
        let err = load_game(&dir).unwrap_err();
        assert!(err.contains("developer"), "{err}");
    }

    #[test]
    fn unknown_launcher_type_is_rejected() {
        let root = TempDir::new().unwrap();
        let dir = package(&root, "g", &MINIMAL.replace("type: steam", "type: bogus"));
        assert!(load_game(&dir).is_err());
    }

    #[test]
    fn unknown_manifest_keys_warn() {
        let root = TempDir::new().unwrap();
        let dir = package(&root, "g", &format!("{MINIMAL}relaseDate: 2019\n"));
        let loaded = load_game(&dir).unwrap();
        assert!(loaded.warnings.iter().any(|w| w.contains("relaseDate")));
    }

    #[test]
    fn invalid_folder_names_are_rejected() {
        assert!(is_valid_game_id("celeste"));
        assert!(is_valid_game_id("Super_Game-2.0"));
        assert!(!is_valid_game_id(""));
        assert!(!is_valid_game_id(".hidden"));
        assert!(!is_valid_game_id("-dash"));
        assert!(!is_valid_game_id("has space"));
        assert!(!is_valid_game_id("ünïcode"));
        assert!(!is_valid_game_id(&"a".repeat(65)));

        let root = TempDir::new().unwrap();
        let dir = package(&root, "bad name", MINIMAL);
        assert!(load_game(&dir).unwrap_err().contains("invalid folder name"));
    }

    #[test]
    fn help_md_is_loaded_and_blank_help_is_ignored() {
        let root = TempDir::new().unwrap();
        let dir = package(&root, "g", MINIMAL);
        std::fs::write(dir.join("help.md"), "## Rules\nWin.").unwrap();
        assert_eq!(
            load_game(&dir).unwrap().game.help_md.as_deref(),
            Some("## Rules\nWin.")
        );
        std::fs::write(dir.join("help.md"), "  \n").unwrap();
        assert_eq!(load_game(&dir).unwrap().game.help_md, None);
    }

    #[test]
    fn controller_layout_folds_aliases_and_drops_unknown_keys() {
        let root = TempDir::new().unwrap();
        let manifest = format!(
            "{MINIMAL}controllerLayout:\n  a: Jump\n  Start: Pause\n  leftstick: Move\n  z: Nope\n  b: \"\"\n"
        );
        let dir = package(&root, "g", &manifest);
        let loaded = load_game(&dir).unwrap();
        let layout = &loaded.game.controller_layout;
        assert_eq!(layout.get("a").map(String::as_str), Some("Jump"));
        assert_eq!(layout.get("menu").map(String::as_str), Some("Pause"));
        assert_eq!(layout.get("leftStick").map(String::as_str), Some("Move"));
        assert!(!layout.contains_key("b"));
        assert_eq!(layout.len(), 3);
        assert!(loaded.warnings.iter().any(|w| w.contains("'z'")));
    }

    #[test]
    fn relative_launcher_paths_resolve_into_the_package() {
        let root = TempDir::new().unwrap();
        let manifest = r#"
title: T
developer: D
players: 1
releaseDate: 2020
launchers:
  - type: executable
    path: bin/game.x86_64
  - type: executable
    path: run.sh
  - type: executable
    path: retroarch
  - type: executable
    path: /usr/bin/true
    workingDir: data
  - type: pcsx2
    isoPath: disc.iso
  - type: proton
    exe: win/Game.exe
"#;
        let dir = package(&root, "g", manifest);
        touch(&dir, "run.sh");
        let opts = load_game(&dir).unwrap().game.launch_options;
        let d = dir.to_string_lossy();
        assert_eq!(
            opts[0].launcher,
            Launcher::Executable {
                path: format!("{d}/bin/game.x86_64"),
                args: vec![],
                working_dir: Some(format!("{d}/bin")),
            }
        );
        assert_eq!(
            opts[1].launcher,
            Launcher::Executable {
                path: format!("{d}/run.sh"),
                args: vec![],
                working_dir: Some(d.to_string()),
            }
        );
        // Bare name not shipped by the package → $PATH lookup, untouched.
        assert_eq!(
            opts[2].launcher,
            Launcher::Executable {
                path: "retroarch".into(),
                args: vec![],
                working_dir: None,
            }
        );
        assert_eq!(
            opts[3].launcher,
            Launcher::Executable {
                path: "/usr/bin/true".into(),
                args: vec![],
                working_dir: Some(format!("{d}/data")),
            }
        );
        assert!(matches!(
            &opts[4].launcher,
            Launcher::Pcsx2 { iso_path, .. } if *iso_path == format!("{d}/disc.iso")
        ));
        assert!(matches!(
            &opts[5].launcher,
            Launcher::Proton { exe, .. } if *exe == format!("{d}/win/Game.exe")
        ));
    }

    #[test]
    fn slugify_produces_stable_ids() {
        assert_eq!(slugify("Retro Classics!"), "retro-classics");
        assert_eq!(slugify("  PlayStation 2 "), "playstation-2");
        assert_eq!(slugify("Über Spiele"), "über-spiele");
        assert_eq!(slugify("!!!"), "");
    }

    #[test]
    fn library_skips_broken_packages_and_resolves_categories() {
        let root = TempDir::new().unwrap();
        package(&root, "celeste", MINIMAL);
        package(&root, "hades", MINIMAL);
        package(&root, "broken", "title: [unclosed");
        std::fs::create_dir_all(root.path().join("no-manifest")).unwrap();
        std::fs::create_dir_all(root.path().join(".trash")).unwrap();

        let lib = load_library(
            root.path(),
            &[
                category(None, "Platformers", &["celeste", "missing", "celeste"]),
                category(Some("all"), "Everything", &["hades", "celeste"]),
                category(None, "Platformers", &[]),
                category(None, "!!!", &[]),
            ],
        );
        let ids: Vec<_> = lib.games.iter().map(|g| g.id.as_str()).collect();
        assert_eq!(ids, vec!["celeste", "hades"]);

        assert_eq!(lib.categories.len(), 3, "duplicate slug is dropped");
        assert_eq!(lib.categories[0].id, "platformers");
        assert_eq!(lib.categories[0].game_ids, vec!["celeste"]);
        // A game may sit in several categories; config order is kept.
        assert_eq!(lib.categories[1].id, "all");
        assert_eq!(lib.categories[1].game_ids, vec!["hades", "celeste"]);
        assert_eq!(lib.categories[2].id, "category-4");
    }

    #[test]
    fn library_of_a_missing_directory_is_empty() {
        let lib = load_library(Path::new("/nonexistent/sidelauncher-games"), &[]);
        assert!(lib.games.is_empty());
        assert!(lib.categories.is_empty());
    }
}
