// SPDX-License-Identifier: GPL-3.0-or-later
use crate::types::LauncherStatus;
use crate::util::lock_or_recover;
use chrono::{DateTime, Utc};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Minimum interval between MQTT publishes triggered purely by controller
/// input. Status / lock / game changes always publish immediately; only the
/// `last_input` bump is throttled - a held stick auto-repeats every 100 ms,
/// which would otherwise produce ~10 full state publishes per second and,
/// with the broker down, grow the publish queue without bound.
const LAST_INPUT_PUBLISH_MIN_INTERVAL: Duration = Duration::from_secs(2);

/// Cross-thread launcher state used for MQTT publish payloads and action
/// handlers. The struct is shared as a single `Arc<SharedLauncherState>`;
/// each field is its own `Mutex` so threads lock only what they need.
///
/// Ownership rules: commands.rs (frontend notifications) and the
/// game-process watcher threads write `launcher_status` / `current_game_id`;
/// the controller thread writes `last_input`; mqtt/actions.rs writes the
/// lock / only-game / category / last-launch fields. The MQTT publish loop
/// only ever reads. `GameProcessManager::game_running` is the source of
/// truth for "is a game process alive" - `launcher_status` is the
/// user-facing state machine layered on top and may briefly disagree during
/// transitions.
pub struct SharedLauncherState {
    /// Current top-level launcher state; see [`LauncherStatus`].
    pub launcher_status: Mutex<LauncherStatus>,
    /// The currently selected game (menu) or running game (playing). None when idle.
    pub current_game_id: Mutex<Option<String>>,
    /// Timestamp of last controller input received by the backend.
    pub last_input: Mutex<DateTime<Utc>>,
    /// Whether the UI is locked (dark overlay, inputs ignored).
    pub locked: Mutex<bool>,
    /// When it was locked last, see [`Self::locked_after`].
    locked_at: Mutex<Option<Instant>>,
    /// When Some(id), the carousel is restricted to that game only.
    pub only_game_id: Mutex<Option<String>>,
    /// When Some(id), the carousel is restricted to games in that category
    /// and the category-cycle controls are hidden - the launcher behaves
    /// as if only that category exists. Cleared via `unlock_category` / an
    /// empty `lock_category` payload.
    pub locked_category_id: Mutex<Option<String>>,
    /// Last `launch_game` request received over MQTT. Set briefly during
    /// dispatch, then cleared so HA's launch-game select widget visually
    /// resets to blank - without this the widget stays "stuck" on the
    /// last-launched id and the user can't re-trigger the same game by
    /// reselecting it.
    pub last_launch_request: Mutex<Option<String>>,
    /// The web page shown over the launcher (`cmd/open_url`), if any.
    pub browser_url: Mutex<Option<String>>,
    /// True while the idle screensaver / game slideshow is on screen.
    pub slideshow_active: Mutex<bool>,
    /// True while the in-game "still there?" auto-close prompt is visible.
    pub in_game_idle_prompt_active: Mutex<bool>,
    /// Instant of the last publish triggered by [`Self::bump_last_input`].
    last_input_published_at: Mutex<Option<Instant>>,
    /// Sending () here signals the MQTT thread to publish the current state immediately.
    pub publish_tx: std::sync::mpsc::Sender<()>,
}

impl SharedLauncherState {
    pub fn new(publish_tx: std::sync::mpsc::Sender<()>) -> Arc<Self> {
        Arc::new(Self {
            launcher_status: Mutex::new(LauncherStatus::Idle),
            current_game_id: Mutex::new(None),
            last_input: Mutex::new(Utc::now()),
            locked: Mutex::new(false),
            locked_at: Mutex::new(None),
            only_game_id: Mutex::new(None),
            locked_category_id: Mutex::new(None),
            last_launch_request: Mutex::new(None),
            browser_url: Mutex::new(None),
            slideshow_active: Mutex::new(false),
            in_game_idle_prompt_active: Mutex::new(false),
            last_input_published_at: Mutex::new(None),
            publish_tx,
        })
    }

    /// Signal the MQTT thread to publish the latest state snapshot.
    pub fn trigger_publish(&self) {
        let _ = self.publish_tx.send(());
    }

    /// Locks or unlocks the screen. The caller tells the page and publishes.
    pub fn set_locked(&self, locked: bool) {
        let mut current = lock_or_recover(&self.locked);
        *current = locked;
        if locked {
            *lock_or_recover(&self.locked_at) = Some(Instant::now());
        }
    }

    /// Locks the screen for the launcher itself, unless it is locked already.
    /// What it returns is for [`Self::take_back_lock`].
    pub fn lock_for_us(&self) -> Option<Instant> {
        let mut locked = lock_or_recover(&self.locked);
        if std::mem::replace(&mut *locked, true) {
            return None;
        }
        let now = Instant::now();
        *lock_or_recover(&self.locked_at) = Some(now);
        Some(now)
    }

    /// Ends the lock [`Self::lock_for_us`] made at `ours`; whether it did.
    /// A lock somebody gave since then is theirs and stays.
    pub fn take_back_lock(&self, ours: Instant) -> bool {
        let mut locked = lock_or_recover(&self.locked);
        let still_ours = *locked && *lock_or_recover(&self.locked_at) == Some(ours);
        if still_ours {
            *locked = false;
        }
        still_ours
    }

    /// Whether the screen is locked, and was after `moment`.
    pub fn locked_after(&self, moment: Instant) -> bool {
        let locked = lock_or_recover(&self.locked);
        *locked && lock_or_recover(&self.locked_at).is_some_and(|at| at > moment)
    }

    /// Record a controller input timestamp and trigger a (throttled) MQTT
    /// publish. The timestamp itself is always updated; only the publish is
    /// rate-limited (see [`LAST_INPUT_PUBLISH_MIN_INTERVAL`]), so the
    /// published `last_input` may lag real input by up to that interval.
    pub fn bump_last_input(&self) {
        if let Ok(mut t) = self.last_input.lock() {
            *t = Utc::now();
        } else {
            log::warn!("mqtt_state: last_input mutex poisoned; skipping bump");
        }
        let should_publish = match self.last_input_published_at.lock() {
            Ok(mut last) => {
                if last.is_none_or(|i| i.elapsed() >= LAST_INPUT_PUBLISH_MIN_INTERVAL) {
                    *last = Some(Instant::now());
                    true
                } else {
                    false
                }
            }
            Err(_) => false,
        };
        if should_publish {
            self.trigger_publish();
        }
    }

    /// Read the current status without mutating anything. Callers use this to
    /// remember what to restore when the transition they are about to make
    /// may turn out to be unwarranted - a failed launch never gets a watcher
    /// thread, so nothing else would ever move the status off `Launching`.
    pub fn status_snapshot(&self) -> LauncherStatus {
        crate::util::lock_or_recover(&self.launcher_status).clone()
    }

    /// Update only the launcher status, then trigger an MQTT publish.
    /// Poisoned-mutex errors are silently ignored (fire-and-forget).
    pub fn set_status(&self, status: LauncherStatus) {
        if let Ok(mut s) = self.launcher_status.lock() {
            *s = status;
        }
        self.trigger_publish();
    }

    /// Record the frontend's selected game, promoting Idle → Menu when a
    /// selection arrives while idle. The read-check-write runs under a
    /// single acquisition of the status lock so a concurrent status change
    /// can't slip between the check and the promotion.
    pub fn select_game(&self, game_id: Option<String>) {
        if let Ok(mut s) = self.launcher_status.lock() {
            if *s == LauncherStatus::Idle && game_id.is_some() {
                *s = LauncherStatus::Menu;
            }
        }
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
    fn status_snapshot_reads_without_publishing() {
        let (s, rx) = fresh();
        assert_eq!(s.status_snapshot(), LauncherStatus::Idle);
        s.set_status(LauncherStatus::Menu);
        assert_eq!(count_publishes(&rx), 1);
        assert_eq!(s.status_snapshot(), LauncherStatus::Menu);
        assert_eq!(count_publishes(&rx), 0);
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
    fn the_launcher_only_takes_back_a_lock_of_its_own() {
        let (s, _rx) = fresh();
        let locked = || *s.locked.lock().unwrap();

        let ours = s.lock_for_us().unwrap();
        assert!(locked() && s.take_back_lock(ours) && !locked());

        // Somebody locks the station while it is locked for an update.
        let ours = s.lock_for_us().unwrap();
        s.set_locked(true);
        assert!(!s.take_back_lock(ours) && locked());

        // Locked by somebody before.
        assert_eq!(s.lock_for_us(), None);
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
    fn bump_last_input_throttles_publishes_but_always_updates_timestamp() {
        let (s, rx) = fresh();
        let before = *s.last_input.lock().unwrap();
        s.bump_last_input();
        assert_eq!(count_publishes(&rx), 1);
        // Bumps inside the throttle window update the timestamp without
        // triggering further publishes.
        s.bump_last_input();
        s.bump_last_input();
        assert_eq!(count_publishes(&rx), 0);
        assert!(*s.last_input.lock().unwrap() >= before);
    }

    #[test]
    fn select_game_promotes_idle_to_menu_under_one_lock() {
        let (s, rx) = fresh();
        s.select_game(Some("celeste".into()));
        assert_eq!(*s.launcher_status.lock().unwrap(), LauncherStatus::Menu);
        assert_eq!(
            s.current_game_id.lock().unwrap().as_deref(),
            Some("celeste")
        );
        assert_eq!(count_publishes(&rx), 1);

        // A selection while already in Menu (or Playing) must not demote
        // or otherwise change the status.
        s.set_status(LauncherStatus::Playing);
        let _ = count_publishes(&rx);
        s.select_game(Some("hk".into()));
        assert_eq!(*s.launcher_status.lock().unwrap(), LauncherStatus::Playing);

        // Clearing the selection while idle stays idle.
        s.set_status(LauncherStatus::Idle);
        s.select_game(None);
        assert_eq!(*s.launcher_status.lock().unwrap(), LauncherStatus::Idle);
    }
}
