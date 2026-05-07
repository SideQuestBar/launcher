// SPDX-License-Identifier: GPL-3.0-or-later
use crate::types::LauncherStatus;
use chrono::{DateTime, Utc};
use std::sync::{Arc, Mutex};

/// Cross-thread launcher state used for MQTT publish payloads and action handlers.
/// Each field is individually Arc<Mutex<_>> so threads lock only what they need.
pub struct SharedLauncherState {
    /// idle / menu / playing
    pub launcher_status: Arc<Mutex<LauncherStatus>>,
    /// The currently selected game (menu) or running game (playing). None when idle.
    pub current_game_id: Arc<Mutex<Option<String>>>,
    /// Timestamp of last controller input received by the backend.
    pub last_input: Arc<Mutex<DateTime<Utc>>>,
    /// Whether the UI is locked (dark overlay, inputs ignored).
    pub locked: Arc<Mutex<bool>>,
    /// When Some(id), the carousel is restricted to that game only.
    pub only_game_id: Arc<Mutex<Option<String>>>,
    /// When Some(id), the carousel is restricted to games in that category
    /// and the category-cycle controls are hidden — the launcher behaves
    /// as if only that category exists. Cleared via `unlock_category` / an
    /// empty `lock_category` payload.
    pub locked_category_id: Arc<Mutex<Option<String>>>,
    /// Last `launch_game` request received over MQTT. Set briefly during
    /// dispatch, then cleared so HA's launch-game select widget visually
    /// resets to blank — without this the widget stays "stuck" on the
    /// last-launched id and the user can't re-trigger the same game by
    /// reselecting it.
    pub last_launch_request: Arc<Mutex<Option<String>>>,
    /// True while the idle screensaver / game slideshow is on screen.
    pub slideshow_active: Arc<Mutex<bool>>,
    /// True while the in-game "still there?" auto-close prompt is visible.
    pub in_game_idle_prompt_active: Arc<Mutex<bool>>,
    /// Sending () here signals the MQTT thread to publish the current state immediately.
    pub publish_tx: std::sync::mpsc::Sender<()>,
}

impl SharedLauncherState {
    pub fn new(publish_tx: std::sync::mpsc::Sender<()>) -> Arc<Self> {
        Arc::new(Self {
            launcher_status: Arc::new(Mutex::new(LauncherStatus::Idle)),
            current_game_id: Arc::new(Mutex::new(None)),
            last_input: Arc::new(Mutex::new(Utc::now())),
            locked: Arc::new(Mutex::new(false)),
            only_game_id: Arc::new(Mutex::new(None)),
            locked_category_id: Arc::new(Mutex::new(None)),
            last_launch_request: Arc::new(Mutex::new(None)),
            slideshow_active: Arc::new(Mutex::new(false)),
            in_game_idle_prompt_active: Arc::new(Mutex::new(false)),
            publish_tx,
        })
    }

    /// Signal the MQTT thread to publish the latest state snapshot.
    pub fn trigger_publish(&self) {
        let _ = self.publish_tx.send(());
    }

    /// Update only the launcher status, then trigger an MQTT publish.
    /// Poisoned-mutex errors are silently ignored (fire-and-forget).
    pub fn set_status(&self, status: LauncherStatus) {
        if let Ok(mut s) = self.launcher_status.lock() {
            *s = status;
        }
        self.trigger_publish();
    }

    /// Update only the current game id, then trigger an MQTT publish.
    /// Poisoned-mutex errors are silently ignored (fire-and-forget).
    pub fn set_current_game(&self, game_id: Option<String>) {
        if let Ok(mut g) = self.current_game_id.lock() {
            *g = game_id;
        }
        self.trigger_publish();
    }

    /// Update both the launcher status and the current game id atomically (per-mutex),
    /// then trigger a single MQTT publish. Poisoned-mutex errors are silently ignored.
    pub fn set_status_and_game(&self, status: LauncherStatus, game_id: Option<String>) {
        if let Ok(mut s) = self.launcher_status.lock() {
            *s = status;
        }
        if let Ok(mut g) = self.current_game_id.lock() {
            *g = game_id;
        }
        self.trigger_publish();
    }

    /// Toggle the slideshow flag (no-op if value unchanged) and trigger a publish.
    pub fn set_slideshow_active(&self, active: bool) {
        let changed = match self.slideshow_active.lock() {
            Ok(mut s) => {
                let prev = *s;
                *s = active;
                prev != active
            }
            Err(_) => false,
        };
        if changed {
            self.trigger_publish();
        }
    }

    /// Toggle the in-game idle prompt flag and trigger a publish.
    pub fn set_in_game_idle_prompt_active(&self, active: bool) {
        let changed = match self.in_game_idle_prompt_active.lock() {
            Ok(mut s) => {
                let prev = *s;
                *s = active;
                prev != active
            }
            Err(_) => false,
        };
        if changed {
            self.trigger_publish();
        }
    }
}
