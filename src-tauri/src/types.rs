// SPDX-License-Identifier: GPL-3.0-or-later
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

/// Typed error returned by `#[tauri::command]` handlers so the frontend can
/// distinguish error kinds. Serialized as `{ kind: "...", message: "..." }`
/// (the message field is omitted for variants without payloads).
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", content = "message", rename_all = "camelCase")]
pub enum LauncherError {
    GameNotFound(String),
    /// The game exists but has no launch option at the requested index.
    LaunchOptionNotFound(String),
    AlreadyRunning,
    /// The game was closed while it was being started, or the launcher itself
    /// is about to end.
    Cancelled,
    ProcessSpawnFailed(String),
    LockPoisoned,
    Io(String),
    /// Currently unconstructed: the crate is Linux-only (`compile_error!`
    /// in lib.rs), so the non-Linux command fallbacks that used to return
    /// this were removed. Kept in the enum (and mirrored in the frontend
    /// types) so a future multi-platform port can return a clear
    /// "not supported on this OS" message without an error-shape change.
    UnsupportedPlatform(String),
    /// The memory cards of the launch (a preset, or a signed-in player's
    /// save) couldn't be set up, so the emulator game is not started (it
    /// would run on a blank or wrong card).
    SavesUnavailable(String),
    /// A player action (sign-in, favourite) failed; the message says why.
    Player(String),
    Other(String),
}

impl std::fmt::Display for LauncherError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LauncherError::GameNotFound(id) => write!(f, "Game '{}' not found", id),
            LauncherError::LaunchOptionNotFound(msg) => {
                write!(f, "Launch option not found: {}", msg)
            }
            LauncherError::AlreadyRunning => write!(f, "A game is already running"),
            LauncherError::Cancelled => write!(f, "The launch was called off"),
            LauncherError::ProcessSpawnFailed(msg) => write!(f, "Failed to spawn process: {}", msg),
            LauncherError::LockPoisoned => write!(f, "Internal mutex was poisoned"),
            LauncherError::Io(msg) => write!(f, "I/O error: {}", msg),
            LauncherError::UnsupportedPlatform(msg) => {
                write!(f, "Not supported on this platform: {}", msg)
            }
            LauncherError::SavesUnavailable(msg) => {
                write!(f, "Memory card unavailable: {}", msg)
            }
            LauncherError::Player(msg) => write!(f, "{}", msg),
            LauncherError::Other(msg) => write!(f, "{}", msg),
        }
    }
}

impl std::error::Error for LauncherError {}

impl From<std::io::Error> for LauncherError {
    fn from(e: std::io::Error) -> Self {
        LauncherError::Io(e.to_string())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LauncherStatus {
    Idle,
    Menu,
    PreLaunching,
    Launching,
    Playing,
    Overlay,
    Exiting,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LockChangedPayload {
    pub locked: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OnlyGameChangedPayload {
    pub only_game_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LockedCategoryChangedPayload {
    pub locked_category_id: Option<String>,
}

/// How to launch a game. `type` field in YAML selects the variant.
///
/// Paths inside a game package's `manifest.yaml` may be relative; the game
/// library loader ([`crate::games`]) resolves them against the game's folder
/// before the launcher ever sees them, so every path here is final.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Launcher {
    /// Spawn an arbitrary executable directly.
    #[serde(rename_all = "camelCase")]
    Executable {
        path: String,
        #[serde(default)]
        args: Vec<String>,
        /// Working directory for the process. Packaged binaries default to
        /// their own folder (many games load assets relative to the CWD).
        #[serde(default)]
        working_dir: Option<String>,
    },
    /// Open a Steam game via `xdg-open steam://rungameid/<appId>`, or with
    /// `steam -applaunch <appId> <args…>` when it has launch parameters. The
    /// game is tracked by scanning `/proc` for Steam's `AppId=<id>` marker.
    #[serde(rename_all = "camelCase")]
    Steam {
        app_id: u64,
        /// Launch parameters, added after the player's own Steam launch options.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        args: Vec<String>,
    },
    /// Launch PCSX2 with a disc image. `extraArgs` override `runners.pcsx2.defaultArgs`.
    #[serde(rename_all = "camelCase")]
    Pcsx2 {
        iso_path: String,
        /// If absent, inherits `runners.pcsx2.defaultArgs` from global config.
        #[serde(default)]
        extra_args: Option<Vec<String>>,
        /// Preset memory cards: a package folder copied fresh before every
        /// launch (see [`crate::memory_cards`]). `None` = the shared cards.
        #[serde(default)]
        memory_cards: Option<String>,
    },
    /// Launch DuckStation with a disc image. `extraArgs` override `runners.duckstation.defaultArgs`.
    #[serde(rename = "duckstation", rename_all = "camelCase")]
    DuckStation {
        iso_path: String,
        /// If absent, inherits `runners.duckstation.defaultArgs` from global config.
        #[serde(default)]
        extra_args: Option<Vec<String>>,
        #[serde(default)]
        memory_cards: Option<String>,
    },
    /// Launch a Windows executable through Proton.
    #[serde(rename_all = "camelCase")]
    Proton {
        /// Path to the Windows .exe to run.
        exe: String,
        /// Custom Proton prefix directory. Defaults to `runners.proton.prefixRoot/<exe-name>`.
        #[serde(default)]
        prefix: Option<String>,
        /// Extra environment variables set for this game only.
        #[serde(default)]
        extra_env: HashMap<String, String>,
        /// Extra arguments passed after the exe. Applied on top of the Proton invocation.
        #[serde(default)]
        extra_args: Option<Vec<String>>,
    },
}

/// Where a launch option's progress starts, for a game with `saves`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveStart {
    /// The signed-in player's own save.
    Own,
    /// Without a save. Becomes the signed-in player's save; a guest's is
    /// thrown away.
    New,
    /// The station's files, for everyone.
    Shared,
    /// This folder's files, fresh for every launch; progress is thrown away.
    Preset(std::path::PathBuf),
    /// The game's common save of this preset (`preset` with `keepProgress`):
    /// one for everybody, on every station, starting as `folder`'s files.
    /// `key` names it on the wire: the folder as written in the manifest,
    /// normalised ([`crate::games::preset_key`]).
    Common {
        folder: std::path::PathBuf,
        key: String,
    },
}

/// The frontend only needs to know which: `own`, `new`, `shared`, `preset`,
/// `common`.
fn save_start_name<S: serde::Serializer>(
    start: &Option<SaveStart>,
    s: S,
) -> Result<S::Ok, S::Error> {
    s.serialize_some(&start.as_ref().map(|start| match start {
        SaveStart::Own => "own",
        SaveStart::New => "new",
        SaveStart::Shared => "shared",
        SaveStart::Preset(_) => "preset",
        SaveStart::Common { .. } => "common",
    }))
}

/// Whether a launch option asks a guest to sign in first (`signIn` in the
/// manifest). Only on a station with player sign-in; elsewhere everyone plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SignIn {
    /// Only a signed-in player can start it.
    Required,
    /// A guest is asked to sign in, and may play without.
    Suggested,
    /// Nobody is asked.
    Optional,
}

/// One way of starting a game (e.g. "Story mode", "Arcade mode"). A game
/// with several options shows a picker in the UI; a game with exactly one
/// launches straight away.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchOption {
    /// Its 1-based position among the manifest's `launchers`, which is what a
    /// category's `launchOptions` names it by. Not always its index + 1: an
    /// option that can't be used on this system isn't loaded.
    #[serde(skip)]
    pub number: usize,
    /// `id` in the manifest: what a category names it by, whatever its
    /// position. `None` for an option without one (it has its `number`).
    pub id: Option<String>,
    pub label: Option<String>,
    pub description: Option<String>,
    /// `launch/<n>.jpg` in the game package, where `n` is the 1-based
    /// position of this option in the manifest.
    pub image_url: Option<String>,
    /// A `personal-save` option: `launcher` is the game's first PCSX2 /
    /// DuckStation option, started on the signed-in player's own memory cards.
    pub personal_save: bool,
    /// `save` / `preset` (+ `keepProgress`). `None`: the player's own save when one is signed
    /// in, the station's files otherwise.
    #[serde(serialize_with = "save_start_name")]
    pub save: Option<SaveStart>,
    /// The SideQuest platform leaderboard shown next to this option
    /// (`leaderboard` in the manifest), and handed to the game as
    /// `SIDEQUEST_LEADERBOARD`.
    pub leaderboard: Option<String>,
    /// `signIn`: `suggested` by default for an option with a leaderboard
    /// (which can't be `optional`), `optional` otherwise.
    pub sign_in: SignIn,
    /// `restartable`: the in-game menu can close the game and start it again
    /// the way it was started.
    pub restartable: bool,
    #[serde(flatten)]
    pub launcher: Launcher,
}

/// A game as the frontend and the MQTT layer see it, assembled from a
/// `games/<id>/` package by [`crate::games::load_library`].
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Game {
    /// The package folder name.
    pub id: String,
    pub title: String,
    pub developer: String,
    pub publisher: Option<String>,
    pub players: String,
    /// ISO 3166-1 alpha-2 codes (or free text) - a game can be a
    /// co-production of several countries.
    pub country: Vec<String>,
    pub release_date: String,
    pub cover_url: Option<String>,
    pub logo_url: Option<String>,
    pub background_url: Option<String>,
    pub screenshot_urls: Vec<String>,
    pub qr_url: Option<String>,
    pub qr_label: Option<String>,
    /// Each string is one paragraph of the game's description.
    pub description: Vec<String>,
    pub tags: Vec<String>,
    /// Never empty: packages without a launch option are rejected at load.
    pub launch_options: Vec<LaunchOption>,
    /// Button → action label, keyed by the canonical control names in
    /// [`crate::games::CONTROLLER_LAYOUT_KEYS`]. Empty when the package
    /// doesn't describe its controls.
    pub controller_layout: BTreeMap<String, String>,
    /// Contents of the package's `help.md`. Surfaced in the in-game menu →
    /// Help; the general launcher help is used as a fallback when this is
    /// absent and the game has no controller layout either.
    pub help_md: Option<String>,
    /// Players keep their progress in this game (`saves`, or a
    /// personal-save option), where player sign-in is on.
    pub saved_progress: bool,
    /// The files that are a player's progress.
    #[serde(skip)]
    pub saves: Option<crate::save_files::SaveRules>,
    /// A draft an admin tries out (remote management's `previews`): in no
    /// category, shown and launched only while a player the platform names
    /// is signed in.
    pub preview: bool,
}

impl Game {
    /// The launch option at `index`, or the first one when `index` is `None`.
    pub fn launch_option(&self, index: Option<usize>) -> Option<&LaunchOption> {
        self.launch_options.get(index.unwrap_or(0))
    }

    /// The folders of the prepared saves its launch options start on.
    pub fn preset_folders(&self) -> Vec<std::path::PathBuf> {
        let of = |o: &LaunchOption| match &o.save {
            Some(SaveStart::Preset(folder) | SaveStart::Common { folder, .. }) => {
                Some(folder.clone())
            }
            _ => None,
        };
        self.launch_options.iter().filter_map(of).collect()
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Category {
    pub id: String,
    pub label: String,
    /// Games in display order. A game may appear in several categories.
    pub game_ids: Vec<String>,
    /// Game id → the launch options this category shows for it, as indices
    /// into [`Game::launch_options`], in display order. A game without an
    /// entry shows all of its options.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub shown_options: BTreeMap<String, Vec<usize>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ControllerInputPayload {
    pub action: String,
    pub gamepad_id: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ControllerConnectionPayload {
    pub gamepad_id: usize,
    pub name: String,
    pub connected: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameStartedPayload {
    pub game_id: String,
    /// [`LaunchOption::restartable`] of the option it was started with.
    pub restartable: bool,
    /// The number of the option it was started with (0-based), and the option
    /// itself: the library may have been reloaded since.
    pub option: usize,
    pub launch_option: Option<LaunchOption>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameStoppedPayload {
    pub game_id: String,
    pub exit_code: Option<i32>,
    /// The game was closed to be started again: `game_started` or
    /// `game_restart_failed` follows.
    pub restarting: bool,
    /// The signed-in player got further: their save has something new in it.
    pub progress_saved: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameRestartFailedPayload {
    pub game_id: String,
    pub error: LauncherError,
}

/// Minimal [`Game`] for unit tests elsewhere in the crate.
#[cfg(test)]
pub(crate) fn sample_game(id: &str, launchers: Vec<Launcher>) -> Game {
    Game {
        id: id.into(),
        title: id.to_uppercase(),
        developer: "Dev".into(),
        publisher: None,
        players: "1".into(),
        country: vec!["US".into()],
        release_date: "2024".into(),
        cover_url: None,
        logo_url: None,
        background_url: None,
        screenshot_urls: vec![],
        qr_url: None,
        qr_label: None,
        description: vec![],
        tags: vec![],
        launch_options: launchers
            .into_iter()
            .enumerate()
            .map(|(i, launcher)| LaunchOption {
                number: i + 1,
                id: None,
                label: None,
                description: None,
                image_url: None,
                personal_save: false,
                save: None,
                leaderboard: None,
                sign_in: SignIn::Optional,
                restartable: false,
                launcher,
            })
            .collect(),
        controller_layout: BTreeMap::new(),
        help_md: None,
        saved_progress: false,
        saves: None,
        preview: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn launch_option_flattens_the_launcher_for_the_frontend() {
        let mut g = sample_game(
            "g",
            vec![Launcher::Steam {
                app_id: 42,
                args: vec![],
            }],
        );
        g.launch_options[0].label = Some("Play".into());
        let v = serde_json::to_value(&g).unwrap();
        assert_eq!(
            v["launchOptions"][0],
            json!({
                "id": null,
                "label": "Play",
                "description": null,
                "imageUrl": null,
                "personalSave": false,
                "save": null,
                "leaderboard": null,
                "signIn": "optional",
                "restartable": false,
                "type": "steam",
                "appId": 42
            })
        );
        assert_eq!(v["controllerLayout"], json!({}));
        assert_eq!(v["country"], json!(["US"]));
    }

    #[test]
    fn launch_option_defaults_to_the_first() {
        let g = sample_game(
            "g",
            vec![
                Launcher::Steam {
                    app_id: 1,
                    args: vec![],
                },
                Launcher::Steam {
                    app_id: 2,
                    args: vec![],
                },
            ],
        );
        assert_eq!(
            g.launch_option(None).unwrap().launcher,
            Launcher::Steam {
                app_id: 1,
                args: vec![]
            }
        );
        assert_eq!(
            g.launch_option(Some(1)).unwrap().launcher,
            Launcher::Steam {
                app_id: 2,
                args: vec![]
            }
        );
        assert!(g.launch_option(Some(2)).is_none());
    }

    #[test]
    fn launcher_error_launch_option_not_found_serializes_with_message() {
        let v = serde_json::to_value(LauncherError::LaunchOptionNotFound("x".into())).unwrap();
        assert_eq!(v, json!({ "kind": "launchOptionNotFound", "message": "x" }));
    }

    // UNIT-R-15: every LauncherError variant must serialise to the
    // {kind, message?} shape that the frontend's `LauncherError` discriminated
    // union (`src/types/index.ts`) expects.

    #[test]
    fn launcher_error_game_not_found_serializes_with_message() {
        let v = serde_json::to_value(LauncherError::GameNotFound("celeste".into())).unwrap();
        assert_eq!(v, json!({ "kind": "gameNotFound", "message": "celeste" }));
    }

    #[test]
    fn launcher_error_already_running_serializes_without_message() {
        let v = serde_json::to_value(LauncherError::AlreadyRunning).unwrap();
        assert_eq!(v, json!({ "kind": "alreadyRunning" }));
    }

    #[test]
    fn launcher_error_cancelled_serializes_without_message() {
        let v = serde_json::to_value(LauncherError::Cancelled).unwrap();
        assert_eq!(v, json!({ "kind": "cancelled" }));
    }

    #[test]
    fn launcher_error_lock_poisoned_serializes_without_message() {
        let v = serde_json::to_value(LauncherError::LockPoisoned).unwrap();
        assert_eq!(v, json!({ "kind": "lockPoisoned" }));
    }

    #[test]
    fn launcher_error_process_spawn_failed_with_message() {
        let v = serde_json::to_value(LauncherError::ProcessSpawnFailed("nope".into())).unwrap();
        assert_eq!(
            v,
            json!({ "kind": "processSpawnFailed", "message": "nope" })
        );
    }

    #[test]
    fn launcher_error_unsupported_platform() {
        let v = serde_json::to_value(LauncherError::UnsupportedPlatform("macOS".into())).unwrap();
        assert_eq!(
            v,
            json!({ "kind": "unsupportedPlatform", "message": "macOS" })
        );
    }

    #[test]
    fn launcher_error_io_and_other() {
        let v = serde_json::to_value(LauncherError::Io("disk full".into())).unwrap();
        assert_eq!(v, json!({ "kind": "io", "message": "disk full" }));
        let v = serde_json::to_value(LauncherError::Other("misc".into())).unwrap();
        assert_eq!(v, json!({ "kind": "other", "message": "misc" }));
    }

    #[test]
    fn launcher_status_serializes_camel_case() {
        // Used by SharedLauncherState and the MQTT state publisher.
        assert_eq!(
            serde_json::to_value(LauncherStatus::PreLaunching).unwrap(),
            json!("preLaunching")
        );
        assert_eq!(
            serde_json::to_value(LauncherStatus::Playing).unwrap(),
            json!("playing")
        );
        assert_eq!(
            serde_json::to_value(LauncherStatus::Overlay).unwrap(),
            json!("overlay")
        );
    }
}
