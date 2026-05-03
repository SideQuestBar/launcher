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
    /// and the category-cycle controls are hidden - the launcher behaves
    /// as if only that category exists. Cleared via `unlock_category` / an
    /// empty `lock_category` payload.
    pub locked_category_id: Arc<Mutex<Option<String>>>,
    /// Last `launch_game` request received over MQTT. Set briefly during
    /// dispatch, then cleared so HA's launch-game select widget visually
    /// resets to blank - without this the widget stays "stuck" on the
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn fresh() -> (Arc<SharedLauncherState>, mpsc::Receiver<()>) {
        let (tx, rx) = mpsc::channel();
        (SharedLauncherState::new(tx), rx)
    }

    fn count_publishes(rx: &mpsc::Receiver<()>) -> usize {
        let mut n = 0;
        while rx.try_recv().is_ok() {
            n += 1;
        }
        n
    }

    #[test]
    fn fresh_state_defaults_to_idle_and_publishes_nothing() {
        let (s, rx) = fresh();
        assert_eq!(*s.launcher_status.lock().unwrap(), LauncherStatus::Idle);
        assert_eq!(*s.current_game_id.lock().unwrap(), None);
        assert!(!*s.locked.lock().unwrap());
        assert_eq!(count_publishes(&rx), 0);
    }

    #[test]
    fn set_status_updates_field_and_publishes() {
        let (s, rx) = fresh();
        s.set_status(LauncherStatus::Playing);
        assert_eq!(*s.launcher_status.lock().unwrap(), LauncherStatus::Playing);
        assert_eq!(count_publishes(&rx), 1);
    }

    #[test]
    fn set_status_and_game_publishes_once_for_two_field_mutation() {
        let (s, rx) = fresh();
        s.set_status_and_game(LauncherStatus::Menu, Some("celeste".into()));
        assert_eq!(*s.launcher_status.lock().unwrap(), LauncherStatus::Menu);
        assert_eq!(
            s.current_game_id.lock().unwrap().as_deref(),
            Some("celeste")
        );
        assert_eq!(
            count_publishes(&rx),
            1,
            "atomic status+game change should publish exactly once"
        );
    }

    #[test]
    fn set_slideshow_active_skips_publish_when_value_unchanged() {
        let (s, rx) = fresh();
        s.set_slideshow_active(false); // already false → no publish
        assert_eq!(count_publishes(&rx), 0);
        s.set_slideshow_active(true);
        assert_eq!(count_publishes(&rx), 1);
        s.set_slideshow_active(true); // unchanged → no publish
        assert_eq!(count_publishes(&rx), 0);
    }

    #[test]
    fn set_in_game_idle_prompt_active_is_idempotent() {
        let (s, rx) = fresh();
        s.set_in_game_idle_prompt_active(true);
        s.set_in_game_idle_prompt_active(true);
        s.set_in_game_idle_prompt_active(true);
        assert_eq!(count_publishes(&rx), 1);
        s.set_in_game_idle_prompt_active(false);
        assert_eq!(count_publishes(&rx), 1);
    }

    #[test]
    fn current_game_id_set_via_setter() {
        let (s, _rx) = fresh();
        s.set_current_game(Some("a".into()));
        assert_eq!(s.current_game_id.lock().unwrap().as_deref(), Some("a"));
        s.set_current_game(None);
        assert_eq!(s.current_game_id.lock().unwrap().clone(), None);
    }
}
