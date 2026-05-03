// SPDX-License-Identifier: GPL-3.0-or-later
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Typed error returned by `#[tauri::command]` handlers so the frontend can
/// distinguish error kinds. Serialized as `{ kind: "...", message: "..." }`
/// (the message field is omitted for variants without payloads).
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", content = "message", rename_all = "camelCase")]
pub enum LauncherError {
    GameNotFound(String),
    AlreadyRunning,
    ProcessSpawnFailed(String),
    LockPoisoned,
    Io(String),
    /// Returned by Linux-only commands (`get_volume`, `set_volume`,
    /// `system_shutdown`, `system_restart`, etc.) when invoked on a
    /// non-Linux build. The launcher targets Linux exclusively at the
    /// moment; this variant exists so the frontend can render a clear
    /// "not supported on this OS" message instead of a confusing Tauri
    /// command failure.
    UnsupportedPlatform(String),
    Other(String),
}

impl std::fmt::Display for LauncherError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LauncherError::GameNotFound(id) => write!(f, "Game '{}' not found", id),
            LauncherError::AlreadyRunning => write!(f, "A game is already running"),
            LauncherError::ProcessSpawnFailed(msg) => write!(f, "Failed to spawn process: {}", msg),
            LauncherError::LockPoisoned => write!(f, "Internal mutex was poisoned"),
            LauncherError::Io(msg) => write!(f, "I/O error: {}", msg),
            LauncherError::UnsupportedPlatform(msg) => {
                write!(f, "Not supported on this platform: {}", msg)
            }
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
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Launcher {
    /// Spawn an arbitrary executable directly.
    Executable {
        path: String,
        #[serde(default)]
        args: Vec<String>,
    },
    /// Open a Steam game via xdg-open. Fire-and-forget (no process monitoring).
    #[serde(rename_all = "camelCase")]
    Steam { app_id: u64 },
    /// Launch PCSX2 with a disc image. `extraArgs` override `runners.pcsx2.defaultArgs`.
    #[serde(rename_all = "camelCase")]
    Pcsx2 {
        iso_path: String,
        /// If absent, inherits `runners.pcsx2.defaultArgs` from global config.
        #[serde(default)]
        extra_args: Option<Vec<String>>,
    },
    /// Launch DuckStation with a disc image. `extraArgs` override `runners.duckstation.defaultArgs`.
    #[serde(rename = "duckstation", rename_all = "camelCase")]
    DuckStation {
        iso_path: String,
        /// If absent, inherits `runners.duckstation.defaultArgs` from global config.
        #[serde(default)]
        extra_args: Option<Vec<String>>,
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Game {
    pub id: String,
    pub title: String,
    pub developer: String,
    #[serde(default)]
    pub publisher: Option<String>,
    pub players: String,
    pub country: String,
    pub release_date: String,
    #[serde(default)]
    pub cover_url: Option<String>,
    #[serde(default)]
    pub logo_url: Option<String>,
    #[serde(default)]
    pub background_url: Option<String>,
    #[serde(default)]
    pub screenshot_urls: Vec<String>,
    #[serde(default)]
    pub qr_url: Option<String>,
    #[serde(default)]
    pub qr_label: Option<String>,
    pub category_id: String,
    pub launcher: Launcher,
    /// Each string is one paragraph of the game's description.
    pub description: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    /// Optional per-game help text in Markdown. Surfaced in the in-game menu
    /// → Help; the general launcher help is used as a fallback when this is
    /// absent or blank.
    #[serde(default)]
    pub help_md: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Category {
    pub id: String,
    pub label: String,
    pub sort_order: u32,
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
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameStoppedPayload {
    pub game_id: String,
    pub exit_code: Option<i32>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameLogPayload {
    pub stream: String,
    pub line: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
