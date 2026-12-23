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
//!     <folder>/ …          preset memory cards a launch option names (`memoryCards`)
//! ```
//!
//! Images are discovered by file name, never referenced from the manifest.
//! The package format is documented for game developers in
//! `docs/game-packages.md`; keep that file, the CLI's `cli/src/lib/package.ts`
//! (`side-launcher-cli check`, which validates packages before they are
//! installed) and the web platform's `shared/utils/package.ts` in sync with
//! the rules enforced here.

use crate::config::{CategoryConfig, LaunchOptionRef};
use crate::save_files::SaveRules;
use crate::types::{Category, Game, LaunchOption, Launcher, SaveStart, SignIn};
use serde::{Deserialize, Deserializer};
use std::collections::{BTreeMap, HashSet};
use std::path::{Component, Path, PathBuf};

pub const MANIFEST_FILE: &str = "manifest.yaml";
pub const HELP_FILE: &str = "help.md";
/// The most the launcher reads of each of the two.
const MAX_TEXT_BYTES: usize = 1024 * 1024;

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
    "saves",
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
    /// Read on its own ([`save_rules`]): a mistake in it must not cost the game.
    #[serde(default)]
    saves: Option<serde_norway::Value>,
}

/// `type: personal-save` - not a [`Launcher`] of its own: it borrows the
/// game's first PCSX2 / DuckStation option (see [`LaunchOption::personal_save`]).
pub const PERSONAL_SAVE_TYPE: &str = "personal-save";

#[derive(Deserialize)]
struct LaunchOptionManifest {
    /// What categories name the option by ([`is_launch_option_id`]). Any YAML
    /// value, so a malformed one only costs the id.
    #[serde(default)]
    id: Option<serde_norway::Value>,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    description: Option<String>,
    /// `own`, `new` or `shared`.
    #[serde(default)]
    save: Option<String>,
    /// A folder of the package with a save to start from.
    #[serde(default)]
    preset: Option<String>,
    /// With `preset`: play on the game's common save of that preset instead
    /// of a fresh copy. Any YAML value, so a malformed one only costs the choice.
    #[serde(default, rename = "keepProgress")]
    keep_progress: Option<serde_norway::Value>,
    /// Id of a SideQuest platform leaderboard. Any YAML value is accepted
    /// here so a malformed one only drops the leaderboard, not the game.
    #[serde(default)]
    leaderboard: Option<serde_norway::Value>,
    /// `required`, `suggested` or `optional`; anything else only costs the choice.
    #[serde(default, rename = "signIn")]
    sign_in: Option<serde_norway::Value>,
    /// The player can restart it from the in-game menu. Any YAML value, so a
    /// malformed one only costs the choice.
    #[serde(default)]
    restartable: Option<serde_norway::Value>,
    #[serde(flatten)]
    launcher: serde_norway::Mapping,
}

impl LaunchOptionManifest {
    fn is_personal_save(&self) -> bool {
        self.launcher.get("type").and_then(|t| t.as_str()) == Some(PERSONAL_SAVE_TYPE)
    }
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

    let content = read_text(dir, MANIFEST_FILE)
        .map_err(|e| format!("'{id}': cannot read {MANIFEST_FILE}: {e}"))?;
    let value: serde_norway::Value = crate::yaml_size::check(&content, MAX_TEXT_BYTES)
        .and_then(|()| serde_norway::from_str(&content))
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
    warnings.extend(miscased_names(dir, &files));
    if id != id.to_ascii_lowercase() {
        warnings.push(format!(
            "the folder name '{id}' has capital letters - the platform only uses lower-case \
             game ids, and on Linux '{id}' and '{}' are different folders",
            id.to_ascii_lowercase()
        ));
    }
    let image = |stem: &str| find_image(&files, stem).map(|name| asset_url(dir, &id, &name));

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
    // `launch/<n>.jpg` follows the manifest position, so images are looked
    // up before a personal-save entry is resolved (or dropped).
    let mut launch_options = Vec::new();
    let mut personal = None;
    let mut option_ids = Vec::new();
    for (i, mut opt) in manifest.launchers.into_iter().enumerate() {
        let n = i + 1;
        let option_id = launch_option_id(opt.id.take(), n, &mut option_ids, &mut warnings);
        let leaderboard = leaderboard_id(opt.leaderboard.take(), n, &mut warnings);
        let sign_in = sign_in_choice(opt.sign_in.take(), n, &mut warnings);
        let restartable = flag(opt.restartable.take(), "restartable", n, &mut warnings);
        let image_url = launch_images
            .get(&(n as u32))
            .map(|name| asset_url(dir, &id, &format!("launch/{name}")));
        if opt.is_personal_save() {
            if personal.is_some() {
                warnings.push(format!(
                    "launchers[{n}]: only one `{PERSONAL_SAVE_TYPE}` option is used - this one is ignored"
                ));
                continue;
            }
            personal = Some((launch_options.len(), n, sign_in));
            launch_options.push(LaunchOption {
                number: n,
                id: option_id,
                label: non_blank(opt.label),
                description: non_blank(opt.description),
                image_url,
                personal_save: true,
                save: None,
                leaderboard,
                // Set once the leaderboard it may borrow is known.
                sign_in: SignIn::Optional,
                restartable,
                // Placeholder until the emulator option is known.
                launcher: Launcher::Steam {
                    app_id: 0,
                    args: vec![],
                },
            });
            continue;
        }
        let keep_progress = flag(opt.keep_progress, "keepProgress", n, &mut warnings);
        let save = save_start(opt.save, opt.preset, keep_progress, dir, n, &mut warnings)
            .map_err(|e| format!("'{id}': launchers[{n}]: {e}"))?;
        let launcher = Launcher::deserialize(serde_norway::Value::Mapping(opt.launcher))
            .map_err(|e| format!("'{id}': launchers[{n}]: {e}"))?;
        launch_options.push(LaunchOption {
            number: n,
            id: option_id,
            label: non_blank(opt.label),
            description: non_blank(opt.description),
            image_url,
            personal_save: false,
            save,
            sign_in: resolve_sign_in(sign_in, leaderboard.is_some(), n, &mut warnings),
            leaderboard,
            restartable,
            launcher: resolve_launcher_paths(launcher, dir)
                .map_err(|e| format!("'{id}': launchers[{n}]: {e}"))?,
        });
    }
    if let Some((index, n, sign_in)) = personal {
        let emulator = launch_options.iter().find_map(|o| match &o.launcher {
            Launcher::Pcsx2 { .. } | Launcher::DuckStation { .. } if !o.personal_save => {
                Some((o.launcher.clone(), o.leaderboard.clone()))
            }
            _ => None,
        });
        match emulator {
            Some((launcher, leaderboard)) => {
                let personal = &mut launch_options[index];
                personal.launcher = without_preset(launcher);
                if personal.leaderboard.is_none() {
                    personal.leaderboard = leaderboard;
                }
                personal.sign_in =
                    resolve_sign_in(sign_in, personal.leaderboard.is_some(), n, &mut warnings);
            }
            None => {
                warnings.push(format!(
                    "launchers[{n}]: `{PERSONAL_SAVE_TYPE}` needs a `pcsx2` or `duckstation` \
                     option to start - ignored"
                ));
                launch_options.remove(index);
                if launch_options.is_empty() {
                    return Err(format!(
                        "'{id}': {MANIFEST_FILE} must define at least one entry under `launchers`"
                    ));
                }
            }
        }
    }

    let screenshot_urls = numbered_images(&dir.join("screenshots"))
        .values()
        .map(|name| asset_url(dir, &id, &format!("screenshots/{name}")))
        .collect();

    let (controller_layout, layout_warnings) =
        normalise_controller_layout(manifest.controller_layout);
    warnings.extend(layout_warnings);

    let help_md = match files.get(HELP_FILE) {
        Some(name) => match read_text(dir, name) {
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

    let saves = save_rules(manifest.saves, &launch_options).unwrap_or_else(|e| {
        warnings.push(format!("{e} - players' progress is not kept"));
        None
    });

    for (i, o) in launch_options.iter_mut().enumerate() {
        let on_preset_cards = matches!(
            &o.launcher,
            Launcher::Pcsx2 {
                memory_cards: Some(_),
                ..
            } | Launcher::DuckStation {
                memory_cards: Some(_),
                ..
            }
        );
        let why = match (&o.save, &saves) {
            (None, _) => continue,
            (_, None) => "the game has no usable `saves`",
            _ if on_preset_cards => "the option has `memoryCards`",
            _ => continue,
        };
        warnings.push(format!(
            "launch option {}: `save` / `preset` is ignored: {why}",
            i + 1
        ));
        o.save = None;
    }
    // Only a station-wide or thrown-away save: nobody's progress is kept.
    let keeps = |o: &LaunchOption| {
        matches!(o.save, None | Some(SaveStart::Own | SaveStart::New))
            && !matches!(
                &o.launcher,
                Launcher::Pcsx2 {
                    memory_cards: Some(_),
                    ..
                } | Launcher::DuckStation {
                    memory_cards: Some(_),
                    ..
                }
            )
    };

    let game = Game {
        saved_progress: launch_options
            .iter()
            .any(|o| o.personal_save || (saves.is_some() && keeps(o))),
        saves,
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
        preview: false,
    };
    Ok(LoadedGame { game, warnings })
}

/// A launch option's `true` or `false` field `key`; anything else is ignored.
fn flag(raw: Option<serde_norway::Value>, key: &str, n: usize, warnings: &mut Vec<String>) -> bool {
    match raw {
        None | Some(serde_norway::Value::Null) => false,
        Some(serde_norway::Value::Bool(keep)) => keep,
        Some(_) => {
            warnings.push(format!(
                "launchers[{n}]: `{key}` must be true or false - ignored"
            ));
            false
        }
    }
}

/// The name of a preset on the wire (its common save): the folder as the
/// manifest writes it, normalised like the platform's `normalizePackagePath`
/// (`\` becomes `/`, empty and `.` segments are dropped), so
/// `./save-presets//all/` is `save-presets/all`. `None` for anything that
/// isn't a folder inside the package.
pub fn preset_key(raw: &str) -> Option<String> {
    let replaced = raw.replace('\\', "/");
    if replaced.starts_with('/') || replaced.starts_with('~') || replaced.contains('\0') {
        return None;
    }
    let segments: Vec<&str> = replaced
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect();
    if segments.is_empty() || segments.contains(&"..") {
        return None;
    }
    Some(segments.join("/"))
}

/// A launch option's `save` / `preset` / `keepProgress`. A preset outside the
/// package is an error like any other path; a word we don't know only costs
/// the choice.
fn save_start(
    save: Option<String>,
    preset: Option<String>,
    keep_progress: bool,
    dir: &Path,
    n: usize,
    warnings: &mut Vec<String>,
) -> Result<Option<SaveStart>, String> {
    if let Some(raw) = non_blank(preset) {
        if save.is_some() {
            warnings.push(format!(
                "launchers[{n}]: `save` is ignored next to `preset`"
            ));
        }
        let key = preset_key(&raw);
        if package_relative("preset", &raw)?.as_os_str().is_empty() || key.is_none() {
            return Err(format!(
                "`preset: {raw}` must be a folder inside the package"
            ));
        }
        let folder = join_in_package(dir, "preset", &raw)?;
        return Ok(Some(match key {
            Some(key) if keep_progress => SaveStart::Common { folder, key },
            _ => SaveStart::Preset(folder),
        }));
    }
    if keep_progress {
        warnings.push(format!(
            "launchers[{n}]: `keepProgress` is ignored without `preset`"
        ));
    }
    Ok(match non_blank(save).as_deref().map(str::trim) {
        None => None,
        Some("own") => Some(SaveStart::Own),
        Some("new") => Some(SaveStart::New),
        Some("shared") => Some(SaveStart::Shared),
        Some(other) => {
            warnings.push(format!(
                "launchers[{n}]: unknown `save: {other}` (own, new or shared) - ignored"
            ));
            None
        }
    })
}

/// The manifest's `saves`, checked.
fn save_rules(
    raw: Option<serde_norway::Value>,
    options: &[LaunchOption],
) -> Result<Option<SaveRules>, String> {
    let Some(raw) = raw.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let rules: SaveRules =
        serde_norway::from_value(raw).map_err(|e| format!("invalid `saves`: {e}"))?;
    if let Some(problem) = rules.problem() {
        return Err(problem);
    }
    if options.iter().any(|o| o.personal_save) {
        return Err(format!(
            "`saves` can't be combined with a `{PERSONAL_SAVE_TYPE}` launch option"
        ));
    }
    Ok(Some(rules))
}

/// A launch option's `leaderboard`: the id of a platform leaderboard,
/// `[A-Za-z0-9-]{1,64}`. Anything else is ignored with a warning.
fn leaderboard_id(
    raw: Option<serde_norway::Value>,
    n: usize,
    warnings: &mut Vec<String>,
) -> Option<String> {
    let raw = raw?;
    if raw.is_null() {
        return None;
    }
    match raw.as_str().map(str::trim) {
        Some(id) if is_leaderboard_id(id) => Some(id.to_string()),
        Some("") => None,
        _ => {
            warnings.push(format!(
                "launchers[{n}]: `leaderboard` must be a leaderboard id (letters, digits and \
                 '-', at most 64) - ignored"
            ));
            None
        }
    }
}

/// A launch option's `id`: `None` when absent, malformed or already taken by an
/// earlier option of the game (then the option is only known by its number).
fn launch_option_id(
    raw: Option<serde_norway::Value>,
    n: usize,
    taken: &mut Vec<String>,
    warnings: &mut Vec<String>,
) -> Option<String> {
    let raw = raw.filter(|v| !v.is_null())?;
    match raw.as_str() {
        Some(id) if is_launch_option_id(id) && !taken.iter().any(|t| t == id) => {
            taken.push(id.to_string());
            Some(id.to_string())
        }
        Some(id) if is_launch_option_id(id) => {
            warnings.push(format!(
                "launchers[{n}]: `id` '{id}' is already used by another launch option - ignored"
            ));
            None
        }
        _ => {
            warnings.push(format!(
                "launchers[{n}]: `id` must be lower-case letters and digits, words joined by '-', \
                 at most 40 characters - ignored"
            ));
            None
        }
    }
}

/// A launch option id (`shared-save`): lower-case letters and digits, words
/// joined by single dashes, at most 40 characters. Mirror of the platform's
/// `isLaunchOptionId` and the CLI's.
pub fn is_launch_option_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 40
        && id.split('-').all(|w| {
            !w.is_empty()
                && w.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

/// A launch option's `signIn` as written: `None` when absent or unknown.
fn sign_in_choice(
    raw: Option<serde_norway::Value>,
    n: usize,
    warnings: &mut Vec<String>,
) -> Option<SignIn> {
    let raw = raw.filter(|v| !v.is_null())?;
    match raw.as_str().map(str::trim) {
        Some("required") => Some(SignIn::Required),
        Some("suggested") => Some(SignIn::Suggested),
        Some("optional") => Some(SignIn::Optional),
        Some("") => None,
        _ => {
            warnings.push(format!(
                "launchers[{n}]: unknown `signIn` (required, suggested or optional) - ignored"
            ));
            None
        }
    }
}

/// A score nobody is asked to sign in for is lost: an option with a
/// leaderboard asks guests at least.
fn resolve_sign_in(
    choice: Option<SignIn>,
    leaderboard: bool,
    n: usize,
    warnings: &mut Vec<String>,
) -> SignIn {
    match (choice, leaderboard) {
        (Some(SignIn::Optional), true) => {
            warnings.push(format!(
                "launchers[{n}]: `signIn: optional` doesn't go with a `leaderboard` - guests are \
                 asked to sign in"
            ));
            SignIn::Suggested
        }
        (Some(choice), _) => choice,
        (None, true) => SignIn::Suggested,
        (None, false) => SignIn::Optional,
    }
}

pub fn is_leaderboard_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// Reads the manifest or the help page. In a package copied by hand either can
/// be a link: to the station's config, or to a device that never ends.
fn read_text(dir: &Path, name: &str) -> Result<String, String> {
    let path = join_in_package(dir, "file", name)?;
    let meta = std::fs::metadata(&path).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("not a regular file".into());
    }
    if meta.len() > MAX_TEXT_BYTES as u64 {
        return Err(format!("larger than {} KiB", MAX_TEXT_BYTES / 1024));
    }
    std::fs::read_to_string(&path).map_err(|e| e.to_string())
}

fn non_blank(s: Option<String>) -> Option<String> {
    s.filter(|s| !s.trim().is_empty())
}

/// `relative` inside package `dir` as a `game-asset://` URL. The query names
/// the file's version: the library reloads while the launcher runs, and a
/// replaced image must not come out of the webview's cache.
fn asset_url(dir: &Path, id: &str, relative: &str) -> String {
    // `games` is a placeholder authority: `game-asset://` resolves the path
    // part under the games directory (see `serve_app_data_file` in lib.rs).
    let url = format!("game-asset://games/{id}/{relative}");
    match std::fs::metadata(dir.join(relative)) {
        Ok(meta) => {
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos());
            format!("{url}?v={:x}-{:x}", meta.len(), modified)
        }
        Err(_) => url,
    }
}

/// Regular files in `dir`, by their exact names. Artwork, `help.md` and the
/// `screenshots/` and `launch/` folders are found by their lower-case names
/// only - the platform and the CLI follow the same rule - so a package
/// behaves the same everywhere on a case-sensitive Linux filesystem.
fn list_files(dir: &Path) -> HashSet<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return HashSet::new();
    };
    entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file() || t.is_symlink()))
        .filter_map(|e| e.file_name().into_string().ok())
        .collect()
}

fn find_image(files: &HashSet<String>, stem: &str) -> Option<String> {
    IMAGE_EXTENSIONS
        .iter()
        .map(|ext| format!("{stem}.{ext}"))
        .find(|name| files.contains(name))
}

/// Package entries that only differ by case from a name the launcher looks
/// for (`Cover.JPG`, `Screenshots/`): they are not picked up, so say so.
fn miscased_names(dir: &Path, files: &HashSet<String>) -> Vec<String> {
    let artwork = |name: &str| {
        name.rsplit_once('.').is_some_and(|(stem, ext)| {
            ["cover", "background", "logo"].contains(&stem) && IMAGE_EXTENSIONS.contains(&ext)
        })
    };
    let mut names: Vec<String> = files
        .iter()
        .filter(|n| {
            let lower = n.to_ascii_lowercase();
            *n.as_str() != lower && (artwork(&lower) || lower == HELP_FILE)
        })
        .cloned()
        .collect();
    if let Ok(entries) = std::fs::read_dir(dir) {
        names.extend(
            entries
                .flatten()
                .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|n| {
                    let lower = n.to_ascii_lowercase();
                    *n != lower && ["screenshots", "launch"].contains(&lower.as_str())
                }),
        );
    }
    names.sort();
    names
        .into_iter()
        .map(|n| {
            format!(
                "'{n}' is not used: the launcher only looks for '{}' (lower-case)",
                n.to_ascii_lowercase()
            )
        })
        .collect()
}

/// `<n>.<ext>` images in `dir` (lower-case extensions), keyed (and therefore
/// sorted) by `n`. Anything else in the folder is ignored.
fn numbered_images(dir: &Path) -> BTreeMap<u32, String> {
    let mut out: BTreeMap<u32, String> = BTreeMap::new();
    let rank = |file: &str| {
        let ext = file.rsplit_once('.').map(|(_, e)| e);
        IMAGE_EXTENSIONS.iter().position(|e| Some(*e) == ext)
    };
    for name in list_files(dir) {
        let Some((stem, ext)) = name.rsplit_once('.') else {
            continue;
        };
        if !IMAGE_EXTENSIONS.contains(&ext) || !stem.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(n) = stem.parse::<u32>() else {
            continue;
        };
        // Two extensions for the same number: keep the preferred one.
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

/// Makes manifest paths absolute. Every file a launch option points at
/// (`isoPath`, `exe`, an executable `path`, `workingDir`) must live inside
/// the package folder, so a manifest can never reach into the rest of the
/// cabinet. The one exception is a bare executable name the package doesn't
/// ship (`retroarch`), which is a `$PATH` lookup.
fn resolve_launcher_paths(launcher: Launcher, game_dir: &Path) -> Result<Launcher, String> {
    let in_package = |field: &str, raw: &str| -> Result<String, String> {
        Ok(path_string(&join_in_package(game_dir, field, raw)?))
    };
    Ok(match launcher {
        Launcher::Executable {
            path,
            args,
            working_dir,
        } => {
            package_relative("path", &path)?;
            // A bare command name (`steam`, `retroarch`) is a $PATH lookup
            // unless the package actually ships a file by that name.
            let packaged = path.contains('/') || game_dir.join(&path).exists();
            let (path, default_cwd) = if packaged {
                let abs = join_in_package(game_dir, "path", &path)?;
                let parent = abs.parent().map(path_string);
                (path_string(&abs), parent)
            } else {
                (path, None)
            };
            let working_dir = match working_dir {
                Some(d) => Some(in_package("workingDir", &d)?),
                None => default_cwd,
            };
            Launcher::Executable {
                path,
                args,
                working_dir,
            }
        }
        Launcher::Pcsx2 {
            iso_path,
            extra_args,
            memory_cards,
        } => Launcher::Pcsx2 {
            iso_path: in_package("isoPath", &iso_path)?,
            extra_args,
            memory_cards: memory_cards
                .map(|d| preset_folder(&in_package, &d))
                .transpose()?,
        },
        Launcher::DuckStation {
            iso_path,
            extra_args,
            memory_cards,
        } => Launcher::DuckStation {
            iso_path: in_package("isoPath", &iso_path)?,
            extra_args,
            memory_cards: memory_cards
                .map(|d| preset_folder(&in_package, &d))
                .transpose()?,
        },
        Launcher::Proton {
            exe,
            prefix,
            extra_env,
            extra_args,
        } => Launcher::Proton {
            exe: in_package("exe", &exe)?,
            prefix,
            extra_env,
            extra_args,
        },
        steam @ Launcher::Steam { .. } => steam,
    })
}

/// A personal-save option starts the disc on the player's cards, never on
/// the preset of the option it borrows.
fn without_preset(launcher: Launcher) -> Launcher {
    match launcher {
        Launcher::Pcsx2 {
            iso_path,
            extra_args,
            ..
        } => Launcher::Pcsx2 {
            iso_path,
            extra_args,
            memory_cards: None,
        },
        Launcher::DuckStation {
            iso_path,
            extra_args,
            ..
        } => Launcher::DuckStation {
            iso_path,
            extra_args,
            memory_cards: None,
        },
        other => other,
    }
}

/// Checks that a manifest path is relative to the package folder and
/// returns it without `.` segments. Absolute paths, `~` and any `..`
/// segment are refused outright rather than normalised, so what the
/// developer wrote is what gets checked.
fn package_relative(field: &str, raw: &str) -> Result<PathBuf, String> {
    let path = Path::new(raw);
    let inside = !raw.trim().is_empty()
        && !raw.contains('\0')
        && !raw.starts_with('~')
        && path
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
    if !inside {
        return Err(format!(
            "`{field}: {raw}` must be a path inside the package folder (e.g. `game.iso` or \
             `bin/game.x86_64`) - absolute paths, `~` and `..` are not allowed"
        ));
    }
    Ok(path
        .components()
        .filter(|c| matches!(c, Component::Normal(_)))
        .collect())
}

/// A preset's `memoryCards` folder: inside the package, and not the package
/// itself - every file in it is copied before each launch, disc image
/// included.
fn preset_folder(
    in_package: &dyn Fn(&str, &str) -> Result<String, String>,
    raw: &str,
) -> Result<String, String> {
    if package_relative("memoryCards", raw)?.as_os_str().is_empty() {
        return Err(format!(
            "`memoryCards: {raw}` must be a folder inside the package (e.g. `saves/complete`), \
             not the package folder itself"
        ));
    }
    in_package("memoryCards", raw)
}

/// `<game_dir>/<raw>`, refused when a symlink makes it resolve outside the
/// package. A file that doesn't exist passes; launching it reports that.
fn join_in_package(game_dir: &Path, field: &str, raw: &str) -> Result<PathBuf, String> {
    let full = game_dir.join(package_relative(field, raw)?);
    if let (Ok(real), Ok(real_dir)) = (full.canonicalize(), game_dir.canonicalize()) {
        if !real.starts_with(&real_dir) {
            return Err(format!(
                "`{field}: {raw}` resolves outside the package folder (to {})",
                real.display()
            ));
        }
    }
    Ok(full)
}

fn path_string(p: &Path) -> String {
    p.to_string_lossy().into_owned()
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

/// Outcome of loading one package folder, kept so remote management can
/// report it. `id` is the folder name.
#[derive(Debug, Clone, PartialEq)]
pub struct PackageReport {
    pub id: String,
    pub loaded: bool,
    /// Why the package was skipped; `None` when it loaded.
    pub error: Option<String>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Library {
    /// Every valid package, sorted by id.
    pub games: Vec<Game>,
    pub categories: Vec<Category>,
    /// One entry per package folder scanned (loaded or skipped), sorted by id.
    pub report: Vec<PackageReport>,
}

/// Scans `games_dir` for packages and resolves the configured categories
/// against them. Broken packages and dangling category entries are logged
/// and skipped - one bad zip must not take the whole cabinet down.
pub fn load_library(games_dir: &Path, categories: &[CategoryConfig]) -> Library {
    let mut games = Vec::new();
    let mut report = Vec::new();
    for (dir, has_manifest) in scan_package_dirs(games_dir) {
        let folder = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !has_manifest {
            report.push(PackageReport {
                id: folder,
                loaded: false,
                error: Some(format!("no {MANIFEST_FILE} inside")),
                warnings: Vec::new(),
            });
            continue;
        }
        match load_game(&dir) {
            Ok(loaded) => {
                for w in &loaded.warnings {
                    log::warn!("game '{}': {w}", loaded.game.id);
                }
                report.push(PackageReport {
                    id: loaded.game.id.clone(),
                    loaded: true,
                    error: None,
                    warnings: loaded.warnings,
                });
                games.push(loaded.game);
            }
            Err(e) => {
                log::error!("skipping game package {e}");
                report.push(PackageReport {
                    id: folder,
                    loaded: false,
                    error: Some(e),
                    warnings: Vec::new(),
                });
            }
        }
    }
    games.sort_by(|a, b| a.id.cmp(&b.id));
    report.sort_by(|a, b| a.id.cmp(&b.id));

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
    Library {
        games,
        categories,
        report,
    }
}

/// Sub-directories of `games_dir`, each paired with whether it contains a
/// manifest. Folders without one (a half-copied package, a scratch dir) are
/// logged and later skipped; hidden folders (including remote management's
/// `.remote-staging`) are skipped silently.
fn scan_package_dirs(games_dir: &Path) -> Vec<(PathBuf, bool)> {
    let entries = match std::fs::read_dir(games_dir) {
        Ok(e) => e,
        Err(e) => {
            log::warn!("cannot read games directory {}: {e}", games_dir.display());
            return Vec::new();
        }
    };
    let mut dirs: Vec<(PathBuf, bool)> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .filter(|p| {
            !p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with('.'))
        })
        .map(|p| {
            let has_manifest = p.join(MANIFEST_FILE).is_file();
            if !has_manifest {
                log::warn!("ignoring {}: no {MANIFEST_FILE} inside", p.display());
            }
            (p, has_manifest)
        })
        .collect();
    dirs.sort();
    dirs
}

pub fn resolve_categories(configs: &[CategoryConfig], games: &[Game]) -> Vec<Category> {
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
        let mut shown_options = BTreeMap::new();
        for gid in &cfg.games {
            let Some(game) = games.iter().find(|g| &g.id == gid) else {
                log::warn!("category '{id}': game '{gid}' is not installed - skipped");
                continue;
            };
            if game_ids.contains(gid) {
                log::warn!("category '{id}': game '{gid}' is listed twice");
                continue;
            }
            if let Some(refs) = cfg.launch_options.get(gid) {
                // A package from before ids: the platform's positions name its options.
                let numbers = cfg
                    .launch_option_numbers
                    .get(gid)
                    .filter(|_| game.launch_options.iter().all(|o| o.id.is_none()));
                let refs: Vec<LaunchOptionRef> = match numbers {
                    Some(numbers) => numbers
                        .iter()
                        .copied()
                        .map(LaunchOptionRef::Number)
                        .collect(),
                    None => refs.clone(),
                };
                let shown = shown_option_indices(&refs, &game.launch_options);
                if shown.len() < refs.len() {
                    let listed: Vec<String> = refs.iter().map(ToString::to_string).collect();
                    log::warn!(
                        "category '{id}': game '{gid}' doesn't have every launch option of [{}] - the others are skipped",
                        listed.join(", ")
                    );
                }
                // Showing every option instead would put the ones this tab
                // leaves out back in it.
                if shown.is_empty() {
                    log::warn!("category '{id}': game '{gid}' has none of the launch options listed - skipped");
                    continue;
                }
                shown_options.insert(gid.clone(), shown);
            }
            game_ids.push(gid.clone());
        }
        for gid in cfg.launch_options.keys() {
            if !cfg.games.contains(gid) {
                log::warn!(
                    "category '{id}': launchOptions names '{gid}', which is not in its games"
                );
            }
        }
        out.push(Category {
            id,
            label: cfg.label.clone(),
            game_ids,
            shown_options,
        });
    }
    out
}

/// A category's launch options (manifest ids or positions) as indices into
/// a game's loaded `options`: in the order given, without repeats or options
/// the game doesn't have here.
fn shown_option_indices(refs: &[LaunchOptionRef], options: &[LaunchOption]) -> Vec<usize> {
    let mut out = Vec::new();
    for r in refs {
        let found = options.iter().position(|o| match r {
            LaunchOptionRef::Number(n) => o.number == *n,
            LaunchOptionRef::Id(id) => o.id.as_deref() == Some(id),
        });
        if let Some(index) = found {
            if !out.contains(&index) {
                out.push(index);
            }
        }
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
            launch_options: Default::default(),
            launch_option_numbers: Default::default(),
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
            Launcher::Steam {
                app_id: 504230,
                args: vec![]
            }
        );
        assert!(g.description.is_empty());
        assert!(g.controller_layout.is_empty());
        assert_eq!(g.help_md, None);
    }

    #[test]
    fn steam_option_reads_launch_parameters() {
        let root = TempDir::new().unwrap();
        let manifest = MINIMAL.replace(
            "appId: 504230",
            "appId: 504230\n    args: [\"-novid\", \"+exec cabinet.cfg\"]",
        );
        let dir = package(&root, "celeste", &manifest);
        let g = load_game(&dir).unwrap().game;
        assert_eq!(
            g.launch_options[0].launcher,
            Launcher::Steam {
                app_id: 504230,
                args: vec!["-novid".into(), "+exec cabinet.cfg".into()],
            }
        );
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

    /// An asset URL without its version query.
    fn unversioned(url: &str) -> &str {
        url.split('?').next().unwrap_or(url)
    }

    #[test]
    fn a_replaced_image_gets_a_new_url() {
        let root = TempDir::new().unwrap();
        let dir = package(&root, "celeste", MINIMAL);
        std::fs::write(dir.join("cover.jpg"), b"old").unwrap();
        let before = load_game(&dir).unwrap().game.cover_url.unwrap();
        assert!(before.starts_with("game-asset://games/celeste/cover.jpg?v="));
        assert_eq!(load_game(&dir).unwrap().game.cover_url.unwrap(), before);

        std::fs::write(dir.join("cover.jpg"), b"newer").unwrap();
        assert_ne!(load_game(&dir).unwrap().game.cover_url.unwrap(), before);
    }

    #[test]
    fn assets_are_discovered_by_convention() {
        let root = TempDir::new().unwrap();
        let dir = package(&root, "celeste", MINIMAL);
        touch(&dir, "cover.jpg");
        touch(&dir, "background.jpg");
        touch(&dir, "logo.png");
        touch(&dir, "screenshots/2.jpg");
        touch(&dir, "screenshots/10.jpg");
        touch(&dir, "screenshots/1.png");
        touch(&dir, "screenshots/notes.txt");
        touch(&dir, "screenshots/title.jpg");
        let g = load_game(&dir).unwrap().game;
        assert_eq!(
            g.cover_url.as_deref().map(unversioned),
            Some("game-asset://games/celeste/cover.jpg")
        );
        assert_eq!(
            g.background_url.as_deref().map(unversioned),
            Some("game-asset://games/celeste/background.jpg")
        );
        assert_eq!(
            g.logo_url.as_deref().map(unversioned),
            Some("game-asset://games/celeste/logo.png")
        );
        // Numeric, not lexicographic, order.
        assert_eq!(
            g.screenshot_urls
                .iter()
                .map(|u| unversioned(u))
                .collect::<Vec<_>>(),
            vec![
                "game-asset://games/celeste/screenshots/1.png",
                "game-asset://games/celeste/screenshots/2.jpg",
                "game-asset://games/celeste/screenshots/10.jpg",
            ]
        );
    }

    #[test]
    fn artwork_names_are_lower_case_only() {
        let root = TempDir::new().unwrap();
        let dir = package(&root, "celeste", MINIMAL);
        touch(&dir, "Cover.JPG");
        touch(&dir, "logo.PNG");
        touch(&dir, "Screenshots/1.jpg");
        touch(&dir, "launch/1.JPG");
        let loaded = load_game(&dir).unwrap();
        let g = &loaded.game;
        assert!(g.cover_url.is_none() && g.logo_url.is_none());
        assert!(g.screenshot_urls.is_empty());
        let text = loaded.warnings.join("\n");
        assert!(text.contains("'Cover.JPG' is not used"), "{text}");
        assert!(text.contains("'Screenshots' is not used"), "{text}");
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
    path: "true"
  - label: Versus
    type: executable
    path: "true"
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
            opts[1].image_url.as_deref().map(unversioned),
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
    path: "true"
    workingDir: ./data/
  - type: pcsx2
    isoPath: ./disc.iso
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
                path: "true".into(),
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
    fn launcher_paths_outside_the_package_are_rejected() {
        let root = TempDir::new().unwrap();
        let outside = TempDir::new().unwrap();
        touch(outside.path(), "secret.iso");
        for (field, value) in [
            ("isoPath", "/media/games/disc.iso"),
            ("isoPath", "~/disc.iso"),
            ("isoPath", "../other-game/disc.iso"),
            ("isoPath", "discs/../../other-game/disc.iso"),
            ("isoPath", "''"),
            ("isoPath", "escape.iso"),
            ("isoPath", "linked/secret.iso"),
        ] {
            let manifest = format!(
                "title: T\ndeveloper: D\nplayers: 1\nreleaseDate: 2020\n\
                 launchers:\n  - type: pcsx2\n    {field}: {value}\n"
            );
            let dir = package(&root, "g", &manifest);
            let _ = std::fs::remove_file(dir.join("escape.iso"));
            let _ = std::fs::remove_file(dir.join("linked"));
            std::os::unix::fs::symlink(outside.path().join("secret.iso"), dir.join("escape.iso"))
                .unwrap();
            std::os::unix::fs::symlink(outside.path(), dir.join("linked")).unwrap();
            let err = load_game(&dir).unwrap_err();
            assert!(
                err.contains("launchers[1]") && err.contains("isoPath"),
                "{value}: {err}"
            );
        }

        for launcher in [
            "type: executable\n    path: /usr/bin/true",
            "type: executable\n    path: ..",
            "type: executable\n    path: run.sh\n    workingDir: /tmp",
            "type: executable\n    path: run.sh\n    workingDir: ../..",
            "type: proton\n    exe: ~/Games/Game.exe",
            "type: duckstation\n    isoPath: /media/games/crash.bin",
        ] {
            let manifest = format!(
                "title: T\ndeveloper: D\nplayers: 1\nreleaseDate: 2020\n\
                 launchers:\n  - type: steam\n    appId: 1\n  - {launcher}\n"
            );
            let dir = package(&root, "h", &manifest);
            let err = load_game(&dir).unwrap_err();
            assert!(err.starts_with("'h': launchers[2]"), "{launcher}: {err}");
        }
    }

    // A package copied by hand can hold links: the help page showed the
    // station's own config, token included.
    #[test]
    fn manifest_and_help_are_only_read_from_inside_the_package() {
        use std::os::unix::fs::symlink;
        let root = TempDir::new().unwrap();
        let outside = TempDir::new().unwrap();
        let secret = package(&outside, "other", MINIMAL).join(MANIFEST_FILE);

        let dir = package(&root, "help", MINIMAL);
        symlink(&secret, dir.join(HELP_FILE)).unwrap();
        let loaded = load_game(&dir).unwrap();
        assert_eq!(loaded.game.help_md, None);
        assert!(
            loaded.warnings[0].starts_with("cannot read help.md: "),
            "{:?}",
            loaded.warnings
        );

        let dir = root.path().join("manifest");
        std::fs::create_dir(&dir).unwrap();
        symlink(&secret, dir.join(MANIFEST_FILE)).unwrap();
        let err = load_game(&dir).unwrap_err();
        assert!(
            err.starts_with("'manifest': cannot read manifest.yaml: "),
            "{err}"
        );

        let dir = package(&root, "inside", MINIMAL);
        std::fs::write(dir.join("rules.md"), "Rules").unwrap();
        symlink("rules.md", dir.join(HELP_FILE)).unwrap();
        let help = load_game(&dir).unwrap().game.help_md;
        assert_eq!(help.as_deref(), Some("Rules"));
    }

    #[test]
    fn manifest_and_help_have_a_size_limit() {
        let root = TempDir::new().unwrap();
        let mebibyte = "x".repeat(1024 * 1024);
        let dir = package(&root, "help", MINIMAL);
        std::fs::write(dir.join(HELP_FILE), &mebibyte).unwrap();
        assert!(load_game(&dir).unwrap().game.help_md.is_some());
        std::fs::write(dir.join(HELP_FILE), format!("{mebibyte}x")).unwrap();
        assert_eq!(load_game(&dir).unwrap().game.help_md, None);

        let dir = package(&root, "manifest", &format!("{MINIMAL}# {mebibyte}"));
        let err = load_game(&dir).unwrap_err();
        assert!(err.contains("cannot read manifest.yaml: "), "{err}");
    }

    #[test]
    fn a_manifest_can_repeat_a_part_with_an_alias() {
        let root = TempDir::new().unwrap();
        let manifest = "title: T\ndeveloper: D\nplayers: 1\nreleaseDate: 2020\nlaunchers:\n  \
             - type: executable\n    path: bin/game\n    args: &args [--full, --lang, de]\n  \
             - type: executable\n    path: bin/other\n    args: *args\n";
        let options = load_game(&package(&root, "g", manifest))
            .unwrap()
            .game
            .launch_options;
        for option in &options {
            assert!(
                matches!(&option.launcher, Launcher::Executable { args, .. } if args.len() == 3),
                "{option:?}"
            );
        }
    }

    // These 12 kB stand for a million values. Ten times the size used up all
    // memory at every start, until the package was deleted.
    #[test]
    fn a_manifest_whose_aliases_stand_for_too_much_is_refused() {
        let root = TempDir::new().unwrap();
        let words = vec!["one"; 1000].join(", ");
        let manifest = format!(
            "{MINIMAL}extra:\n  - &a [{words}]\n{}",
            "  - *a\n".repeat(1000)
        );
        let err = load_game(&package(&root, "g", &manifest)).unwrap_err();
        assert!(err.contains("aliases"), "{err}");
    }

    const PS2: &str = "title: T\ndeveloper: D\nplayers: 1\nreleaseDate: 2020\nlaunchers:\n";

    #[test]
    fn memory_cards_resolve_into_the_package() {
        let root = TempDir::new().unwrap();
        let manifest = format!(
            "{PS2}  - type: pcsx2\n    isoPath: ico.iso\n    memoryCards: saves/complete\n\
             \x20 - type: duckstation\n    isoPath: crash.chd\n"
        );
        let dir = package(&root, "g", &manifest);
        let opts = load_game(&dir).unwrap().game.launch_options;
        let d = dir.to_string_lossy();
        assert!(matches!(
            &opts[0].launcher,
            Launcher::Pcsx2 { memory_cards: Some(m), .. } if *m == format!("{d}/saves/complete")
        ));
        assert!(matches!(
            &opts[1].launcher,
            Launcher::DuckStation {
                memory_cards: None,
                ..
            }
        ));

        let dir = package(
            &root,
            "h",
            &format!("{PS2}  - type: pcsx2\n    isoPath: ico.iso\n    memoryCards: ../x\n"),
        );
        let err = load_game(&dir).unwrap_err();
        assert!(err.contains("memoryCards"), "{err}");

        // The package root would copy the disc image before every launch.
        for (id, root_dir) in [("i", "."), ("j", "./")] {
            let dir = package(
                &root,
                id,
                &format!(
                    "{PS2}  - type: pcsx2\n    isoPath: ico.iso\n    memoryCards: '{root_dir}'\n"
                ),
            );
            let err = load_game(&dir).unwrap_err();
            assert!(err.contains("not the package folder itself"), "{err}");
        }
    }

    #[test]
    fn save_rules_are_read_and_a_mistake_only_costs_the_saves() {
        let root = TempDir::new().unwrap();
        let load = |id: &str, extra: &str| {
            let dir = package(
                &root,
                id,
                &format!("{PS2}  - type: pcsx2\n    isoPath: ico.iso\n{extra}"),
            );
            load_game(&dir).unwrap()
        };
        let ok = load(
            "a",
            "saves:\n  folder: '{memoryCards}'\n  files: [ICO.ps2, '!*.bak']\n",
        );
        assert!(ok.game.saved_progress);
        assert_eq!(ok.game.saves.unwrap().files, ["ICO.ps2", "!*.bak"]);
        // One rule, or a block with one rule per line.
        let block = load(
            "b",
            "saves:\n  folder: saves\n  files: |\n    *.sav\n    !x.sav\n",
        );
        assert_eq!(block.game.saves.unwrap().files, ["*.sav", "!x.sav"]);
        assert!(!load("c", "").game.saved_progress);

        for (id, bad) in [
            ("d", "saves: yes\n"),
            ("e", "saves:\n  folder: ../x\n  files: ['*']\n"),
            ("f", "saves:\n  folder: x\n  files: ['!a']\n"),
        ] {
            let loaded = load(id, bad);
            assert!(loaded.game.saves.is_none() && !loaded.game.saved_progress);
            assert!(
                loaded.warnings.iter().any(|w| w.contains("not kept")),
                "{bad}"
            );
        }
        let both = load(
            "g",
            "  - type: personal-save\nsaves:\n  folder: x\n  files: ['*']\n",
        );
        assert!(both.game.saves.is_none() && both.game.saved_progress);
        assert!(both.warnings.iter().any(|w| w.contains("personal-save")));
    }

    #[test]
    fn launch_options_say_where_progress_starts() {
        let root = TempDir::new().unwrap();
        let option = |extra: &str| format!("  - type: steam\n    appId: 1\n{extra}");
        let saves = "saves:\n  folder: ~/x\n  files: ['*']\n";
        let load = |id: &str, body: String| {
            let dir = package(&root, id, &format!("{PS2}{body}"));
            load_game(&dir).map(|l| (l, dir))
        };
        let all = [
            option(""),
            option("    save: own\n"),
            option("    save: new\n"),
            option("    save: shared\n"),
            option("    preset: saves/complete\n"),
            option("    save: sideways\n"),
        ]
        .concat();
        let (loaded, dir) = load("a", format!("{all}{saves}")).unwrap();
        let starts: Vec<_> = loaded
            .game
            .launch_options
            .iter()
            .map(|o| o.save.clone())
            .collect();
        assert_eq!(
            starts,
            [
                None,
                Some(SaveStart::Own),
                Some(SaveStart::New),
                Some(SaveStart::Shared),
                Some(SaveStart::Preset(dir.join("saves/complete"))),
                None,
            ]
        );
        assert!(loaded.game.saved_progress);
        assert!(loaded.warnings.iter().any(|w| w.contains("sideways")));
        let v = serde_json::to_value(&loaded.game.launch_options).unwrap();
        assert_eq!(
            (&v[0]["save"], &v[4]["save"]),
            (&serde_json::Value::Null, &"preset".into())
        );

        // Without `saves` there is nothing to choose.
        let (loaded, _) = load("b", all).unwrap();
        assert!(loaded.game.launch_options.iter().all(|o| o.save.is_none()));
        // Nothing here keeps a player's progress.
        let (loaded, _) = load("c", format!("{}{saves}", option("    save: shared\n"))).unwrap();
        assert!(!loaded.game.saved_progress);
        for bad in ["../other", "/etc", "."] {
            assert!(load(
                "d",
                format!("{}{saves}", option(&format!("    preset: {bad}\n")))
            )
            .is_err());
        }
    }

    #[test]
    fn a_preset_keeps_progress_as_a_common_save_only_with_keep_progress() {
        let root = TempDir::new().unwrap();
        let option = |extra: &str| format!("  - type: steam\n    appId: 1\n{extra}");
        let saves = "saves:\n  folder: ~/x\n  files: ['*']\n";
        let all = [
            option("    preset: ./saves//complete/\n    keepProgress: true\n"),
            option("    preset: saves/complete\n    keepProgress: false\n"),
            option("    keepProgress: true\n"),
            option("    save: new\n    keepProgress: true\n"),
            option("    preset: saves/complete\n    keepProgress: often\n"),
        ]
        .concat();
        let dir = package(&root, "a", &format!("{PS2}{all}{saves}"));
        let loaded = load_game(&dir).unwrap();
        let starts: Vec<_> = loaded
            .game
            .launch_options
            .iter()
            .map(|o| o.save.clone())
            .collect();
        let folder = dir.join("saves/complete");
        assert_eq!(
            starts,
            [
                Some(SaveStart::Common {
                    folder: folder.clone(),
                    key: "saves/complete".into(),
                }),
                Some(SaveStart::Preset(folder.clone())),
                None,
                Some(SaveStart::New),
                Some(SaveStart::Preset(folder)),
            ]
        );
        let ignored: Vec<_> = loaded
            .warnings
            .iter()
            .filter(|w| w.contains("`keepProgress` is ignored without `preset`"))
            .collect();
        assert_eq!(ignored.len(), 2, "{:?}", loaded.warnings);
        assert!(loaded
            .warnings
            .iter()
            .any(|w| w.contains("launchers[5]") && w.contains("true or false")));
        let v = serde_json::to_value(&loaded.game.launch_options).unwrap();
        assert_eq!(v[0]["save"], "common");
        // A common save is nobody's progress.
        let only = package(
            &root,
            "b",
            &format!(
                "{PS2}{}{saves}",
                option("    preset: saves/complete\n    keepProgress: true\n")
            ),
        );
        assert!(!load_game(&only).unwrap().game.saved_progress);
        // Without `saves` there is no common save either.
        let bare = package(&root, "c", &format!("{PS2}{all}"));
        let loaded = load_game(&bare).unwrap();
        assert!(loaded.game.launch_options.iter().all(|o| o.save.is_none()));
    }

    #[test]
    fn preset_keys_are_normalised_like_the_platform_does() {
        for (raw, key) in [
            ("save-presets/chapter-3", "save-presets/chapter-3"),
            ("./save-presets//all/", "save-presets/all"),
            ("save-presets\\all\\", "save-presets/all"),
            ("a/./b", "a/b"),
            ("complete", "complete"),
        ] {
            assert_eq!(preset_key(raw).as_deref(), Some(key), "{raw}");
        }
        for bad in ["", ".", "./", "/etc", "~/x", "a/../b", "..", "a\0b"] {
            assert_eq!(preset_key(bad), None, "{bad}");
        }
    }

    #[test]
    fn leaderboard_ids_are_kept_and_malformed_ones_ignored() {
        let root = TempDir::new().unwrap();
        let manifest = r#"
title: T
developer: D
players: "1"
releaseDate: "2024"
launchers:
  - label: Race
    type: executable
    path: "true"
    leaderboard: 3f2b8c1e-0d4a-4b7e-9f00-123456789abc
  - label: Bad
    type: executable
    path: "true"
    leaderboard: "../../etc"
  - label: Number
    type: executable
    path: "true"
    leaderboard: 12
  - label: None
    type: executable
    path: "true"
"#;
        let dir = package(&root, "lb", manifest);
        let loaded = load_game(&dir).unwrap();
        let opts = &loaded.game.launch_options;
        assert_eq!(opts.len(), 4, "a bad leaderboard never drops the option");
        assert_eq!(
            opts[0].leaderboard.as_deref(),
            Some("3f2b8c1e-0d4a-4b7e-9f00-123456789abc")
        );
        assert_eq!(opts[1].leaderboard, None);
        assert_eq!(opts[2].leaderboard, None);
        assert_eq!(opts[3].leaderboard, None);
        let text = loaded.warnings.join("\n");
        assert!(text.contains("launchers[2]: `leaderboard`"), "{text}");
        assert!(text.contains("launchers[3]: `leaderboard`"), "{text}");
        let v = serde_json::to_value(&opts[0]).unwrap();
        assert_eq!(v["leaderboard"], "3f2b8c1e-0d4a-4b7e-9f00-123456789abc");
    }

    #[test]
    fn only_options_that_say_so_can_be_restarted() {
        let root = TempDir::new().unwrap();
        let yaml = format!(
            "{PS2}  - type: pcsx2\n    isoPath: ico.iso\n    restartable: true\n\
             \x20 - type: pcsx2\n    isoPath: ico.iso\n    restartable: often\n\
             \x20 - type: personal-save\n    restartable: true\n"
        );
        let loaded = load_game(&package(&root, "ico", &yaml)).unwrap();
        let restartable: Vec<bool> = loaded
            .game
            .launch_options
            .iter()
            .map(|o| o.restartable)
            .collect();
        assert_eq!(restartable, [true, false, true]);
        let text = loaded.warnings.join("\n");
        assert!(
            text.contains("launchers[2]: `restartable` must be true or false"),
            "{text}"
        );
    }

    #[test]
    fn sign_in_defaults_to_suggested_with_a_leaderboard() {
        let root = TempDir::new().unwrap();
        let manifest = r#"
title: T
developer: D
players: "1"
releaseDate: "2024"
launchers:
  - type: executable
    path: "true"
  - type: executable
    path: "true"
    leaderboard: board-1
  - type: executable
    path: "true"
    signIn: required
  - type: executable
    path: "true"
    signIn: suggested
  - type: executable
    path: "true"
    leaderboard: board-1
    signIn: optional
  - type: executable
    path: "true"
    leaderboard: board-1
    signIn: required
  - type: executable
    path: "true"
    signIn: always
"#;
        let dir = package(&root, "si", manifest);
        let loaded = load_game(&dir).unwrap();
        let choices: Vec<_> = loaded
            .game
            .launch_options
            .iter()
            .map(|o| o.sign_in)
            .collect();
        assert_eq!(
            choices,
            [
                SignIn::Optional,
                SignIn::Suggested,
                SignIn::Required,
                SignIn::Suggested,
                SignIn::Suggested,
                SignIn::Required,
                SignIn::Optional,
            ]
        );
        let text = loaded.warnings.join("\n");
        assert!(text.contains("launchers[5]: `signIn: optional`"), "{text}");
        assert!(text.contains("launchers[7]: unknown `signIn`"), "{text}");
        assert!(!text.contains("unknown manifest key"), "{text}");
        let v = serde_json::to_value(&loaded.game.launch_options).unwrap();
        assert_eq!(
            (&v[0]["signIn"], &v[1]["signIn"], &v[2]["signIn"]),
            (&"optional".into(), &"suggested".into(), &"required".into())
        );
    }

    #[test]
    fn personal_save_asks_guests_for_the_leaderboard_it_borrows() {
        let root = TempDir::new().unwrap();
        let manifest = format!(
            "{PS2}  - type: pcsx2\n    isoPath: ico.iso\n    leaderboard: board-1\n\
             \x20 - type: personal-save\n"
        );
        let dir = package(&root, "ico", &manifest);
        let opts = load_game(&dir).unwrap().game.launch_options;
        assert_eq!(opts[1].sign_in, SignIn::Suggested);
    }

    #[test]
    fn personal_save_inherits_the_emulator_options_leaderboard() {
        let root = TempDir::new().unwrap();
        let manifest = format!(
            "{PS2}  - type: pcsx2\n    isoPath: ico.iso\n    leaderboard: board-1\n\
             \x20 - type: personal-save\n"
        );
        let dir = package(&root, "ico", &manifest);
        let opts = load_game(&dir).unwrap().game.launch_options;
        assert_eq!(opts[1].leaderboard.as_deref(), Some("board-1"));

        let own = format!(
            "{PS2}  - type: pcsx2\n    isoPath: ico.iso\n    leaderboard: board-1\n\
             \x20 - type: personal-save\n    leaderboard: board-2\n"
        );
        let dir = package(&root, "ico2", &own);
        let opts = load_game(&dir).unwrap().game.launch_options;
        assert_eq!(opts[1].leaderboard.as_deref(), Some("board-2"));
    }

    #[test]
    fn personal_save_borrows_the_first_emulator_option() {
        let root = TempDir::new().unwrap();
        let manifest = format!(
            "{PS2}  - type: steam\n    appId: 1\n\
             \x20 - type: personal-save\n    label: My saves\n    description: Yours.\n\
             \x20 - type: pcsx2\n    isoPath: ico.iso\n    memoryCards: saves/all\n    extraArgs: [-x]\n\
             \x20 - type: personal-save\n    label: Twice\n"
        );
        let dir = package(&root, "ico", &manifest);
        touch(&dir, "launch/2.jpg");
        let loaded = load_game(&dir).unwrap();
        let opts = &loaded.game.launch_options;
        assert_eq!(opts.len(), 3, "the second personal-save is dropped");
        let personal = &opts[1];
        assert!(personal.personal_save);
        assert_eq!(personal.label.as_deref(), Some("My saves"));
        assert_eq!(
            personal.image_url.as_deref().map(unversioned),
            Some("game-asset://games/ico/launch/2.jpg"),
            "images keep the manifest position"
        );
        // Same disc and arguments, but never the preset's cards.
        assert_eq!(
            personal.launcher,
            Launcher::Pcsx2 {
                iso_path: format!("{}/ico.iso", dir.to_string_lossy()),
                extra_args: Some(vec!["-x".into()]),
                memory_cards: None,
            }
        );
        assert!(!opts[2].personal_save);
        assert!(loaded.warnings.iter().any(|w| w.contains("launchers[4]")));
        let v = serde_json::to_value(personal).unwrap();
        assert_eq!(v["personalSave"], true);
        assert_eq!(v["type"], "pcsx2");
    }

    #[test]
    fn personal_save_without_an_emulator_option_is_dropped() {
        let root = TempDir::new().unwrap();
        let dir = package(
            &root,
            "g",
            &format!("{PS2}  - type: steam\n    appId: 1\n  - type: personal-save\n"),
        );
        let loaded = load_game(&dir).unwrap();
        assert_eq!(loaded.game.launch_options.len(), 1);
        assert!(loaded
            .warnings
            .iter()
            .any(|w| w.contains("personal-save") && w.contains("pcsx2")));

        let dir = package(&root, "h", &format!("{PS2}  - type: personal-save\n"));
        assert!(load_game(&dir).unwrap_err().contains("at least one"));
    }

    #[test]
    fn a_category_shows_only_the_launch_options_it_lists() {
        let root = TempDir::new().unwrap();
        let two =
            format!("{MINIMAL}  - type: steam\n    appId: 2\n  - type: steam\n    appId: 3\n");
        package(&root, "thps4", &two);
        package(&root, "celeste", MINIMAL);
        let pinned = |numbers: &[usize]| CategoryConfig {
            launch_options: BTreeMap::from([(
                "thps4".to_string(),
                numbers
                    .iter()
                    .copied()
                    .map(LaunchOptionRef::Number)
                    .collect(),
            )]),
            ..category(None, "Challenges", &["thps4", "celeste"])
        };

        let lib = load_library(root.path(), &[pinned(&[3, 2, 3, 9, 0])]);
        let cat = &lib.categories[0];
        assert_eq!(cat.game_ids, vec!["thps4", "celeste"]);
        // 1-based in the config, indices here, in the order given.
        assert_eq!(cat.shown_options["thps4"], vec![2, 1]);
        assert!(!cat.shown_options.contains_key("celeste"));

        // None of the listed options exists: the game is left out rather
        // than shown with every option.
        let lib = load_library(root.path(), &[pinned(&[7])]);
        assert_eq!(lib.categories[0].game_ids, vec!["celeste"]);
        assert!(lib.categories[0].shown_options.is_empty());

        // An option that isn't loaded (here a personal-save without an
        // emulator option) doesn't shift what the numbers mean.
        let dropped = format!("{MINIMAL}  - type: personal-save\n  - type: steam\n    appId: 3\n");
        package(&root, "thps4", &dropped);
        let lib = load_library(root.path(), &[pinned(&[3])]);
        assert_eq!(lib.categories[0].shown_options["thps4"], vec![1]);
        assert_eq!(lib.games[1].launch_options.len(), 2);

        let yaml = "label: Challenges\ngames: [thps4]\nlaunchOptions:\n  thps4: [2, alcatraz]\n";
        let cfg: CategoryConfig = serde_norway::from_str(yaml).unwrap();
        assert_eq!(
            cfg.launch_options["thps4"],
            vec![
                LaunchOptionRef::Number(2),
                LaunchOptionRef::Id("alcatraz".into())
            ]
        );
    }

    #[test]
    fn a_category_names_launch_options_by_id_wherever_they_are() {
        let root = TempDir::new().unwrap();
        let manifest = format!(
            "{MINIMAL}    id: game\n  - type: steam\n    appId: 2\n    id: alcatraz\n\
             \x20 - type: steam\n    appId: 3\n"
        );
        package(&root, "thps4", &manifest);
        let by = |refs: Vec<LaunchOptionRef>, numbers: Option<Vec<usize>>| CategoryConfig {
            launch_options: BTreeMap::from([("thps4".to_string(), refs)]),
            launch_option_numbers: numbers
                .map(|n| BTreeMap::from([("thps4".to_string(), n)]))
                .unwrap_or_default(),
            ..category(None, "Challenges", &["thps4"])
        };
        let id = |s: &str| LaunchOptionRef::Id(s.into());

        let lib = load_library(
            root.path(),
            &[by(vec![id("alcatraz"), id("gone"), id("game")], None)],
        );
        assert_eq!(lib.categories[0].shown_options["thps4"], vec![1, 0]);
        assert_eq!(
            lib.games[0].launch_options[1].id.as_deref(),
            Some("alcatraz")
        );
        assert_eq!(lib.games[0].launch_options[2].id, None);

        // The platform's positions only count for a manifest without ids.
        let lib = load_library(root.path(), &[by(vec![id("alcatraz")], Some(vec![3]))]);
        assert_eq!(lib.categories[0].shown_options["thps4"], vec![1]);
        let old =
            format!("{MINIMAL}  - type: steam\n    appId: 2\n  - type: steam\n    appId: 3\n");
        package(&root, "thps4", &old);
        let lib = load_library(root.path(), &[by(vec![id("alcatraz")], Some(vec![3]))]);
        assert_eq!(lib.categories[0].shown_options["thps4"], vec![2]);
    }

    #[test]
    fn launch_option_ids_are_kept_once_and_malformed_ones_ignored() {
        assert!(is_launch_option_id("shared-save"));
        assert!(is_launch_option_id("alcatraz2"));
        for bad in [
            "",
            "Shared",
            "a--b",
            "-a",
            "a-",
            "a_b",
            "a b",
            &"x".repeat(41),
        ] {
            assert!(!is_launch_option_id(bad), "{bad:?}");
        }
        let root = TempDir::new().unwrap();
        let manifest = format!(
            "{MINIMAL}    id: play\n  - type: steam\n    appId: 2\n    id: play\n\
             \x20 - type: steam\n    appId: 3\n    id: Not An Id\n\
             \x20 - type: steam\n    appId: 4\n    id: 7\n"
        );
        let dir = package(&root, "game", &manifest);
        let loaded = load_game(&dir).unwrap();
        let ids: Vec<_> = loaded
            .game
            .launch_options
            .iter()
            .map(|o| o.id.clone())
            .collect();
        assert_eq!(ids, vec![Some("play".to_string()), None, None, None]);
        assert!(loaded
            .warnings
            .iter()
            .any(|w| w.contains("launchers[2]") && w.contains("already used")));
        assert!(loaded.warnings.iter().any(|w| w.contains("launchers[3]")));
        let v = serde_json::to_value(&loaded.game.launch_options[0]).unwrap();
        assert_eq!(v["id"], "play");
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
    fn library_reports_every_package_folder_by_id() {
        let root = TempDir::new().unwrap();
        package(&root, "celeste", MINIMAL);
        package(&root, "broken", "title: [unclosed");
        std::fs::create_dir_all(root.path().join("no-manifest")).unwrap();
        std::fs::create_dir_all(root.path().join(".remote-staging/pkgs/x")).unwrap();

        let lib = load_library(root.path(), &[]);
        let ids: Vec<_> = lib.report.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["broken", "celeste", "no-manifest"]);

        let celeste = &lib.report[1];
        assert!(celeste.loaded);
        assert_eq!(celeste.error, None);
        assert!(celeste.warnings.iter().any(|w| w.contains("cover")));

        let broken = &lib.report[0];
        assert!(!broken.loaded);
        assert!(broken.error.as_deref().unwrap().contains("not valid YAML"));
        assert!(lib.report[2].error.as_deref().unwrap().contains("manifest"));
    }

    #[test]
    fn library_of_a_missing_directory_is_empty() {
        let lib = load_library(Path::new("/nonexistent/sidelauncher-games"), &[]);
        assert!(lib.games.is_empty());
        assert!(lib.categories.is_empty());
    }
}
