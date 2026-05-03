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
}
