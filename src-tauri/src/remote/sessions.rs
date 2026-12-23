// SPDX-License-Identifier: GPL-3.0-or-later
//! Game-session records and their durable outbox.
//!
//! [`SessionTracker`] remembers what was launched (game, option, controllers)
//! and turns the watcher's end-of-session callback into a [`SessionRecord`].
//! Records are appended to `<appdata>/remote/sessions.jsonl` (one JSON object
//! per line, fsynced) on the game-exit path - a local write only, the upload
//! happens later on the remote thread. An entry leaves the outbox only after
//! `POST /sessions` accepted the batch holding it.
//!
//! `durationSecs` is the same number the playtime totals use (see
//! `game_process/launchers.rs`): wall time from the moment the game was
//! detected running until it exited, *including* time spent paused in the
//! in-game menu. `startedAt` is derived as `endedAt - durationSecs` so the
//! three fields always agree.
//!
//! A game restarted from the in-game menu stays one session: its tries add up
//! ([`SessionTracker::carry_over`]), the seconds between them don't count. The
//! record lists how long each one lasted (`tries`).

use super::outbox::{JsonlOutbox, OutboxRecord};
use crate::util::lock_or_recover;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;

/// Server-side cap on one `POST /sessions`.
pub const MAX_BATCH: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRecord {
    pub id: String,
    pub game_id: String,
    /// 1-based, like MQTT `launch_game`.
    pub launch_option: u32,
    pub started_at: String,
    pub ended_at: String,
    pub duration_secs: u64,
    pub controllers_at_start: u32,
    pub controllers_max: u32,
    pub revision: Option<String>,
    /// The player session active when the game started; `None` for guests.
    /// Absent from lines written before players existed.
    #[serde(default)]
    pub session_id: Option<String>,
    /// Seconds of every try, in the order they were played; together
    /// `duration_secs`. One entry when the game was never restarted. Absent
    /// from lines written before games could be.
    #[serde(default)]
    pub tries: Vec<u64>,
}

#[derive(Debug, Clone)]
struct Pending {
    game_id: String,
    launch_option: u32,
    controllers_at_start: u32,
    controllers_max: u32,
    session_id: Option<String>,
    /// Seconds of each try that ended with a restart.
    tries: Vec<u64>,
}

/// The session in progress, if any. One at a time - the launcher only ever
/// runs one game.
pub struct SessionTracker {
    current: Mutex<Option<Pending>>,
    revision: Mutex<Option<String>>,
}

fn clamp_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

impl SessionTracker {
    pub fn new(revision: Option<String>) -> Self {
        Self {
            current: Mutex::new(None),
            revision: Mutex::new(revision),
        }
    }

    /// The deployment revision sessions are now played on.
    pub fn set_revision(&self, revision: Option<String>) {
        *lock_or_recover(&self.revision) = revision;
    }

    /// A launch succeeded. `option` is the 0-based launch-option index;
    /// `session_id` the signed-in player's session, if any.
    pub fn begin(
        &self,
        game_id: &str,
        option: Option<usize>,
        controllers: usize,
        session_id: Option<String>,
    ) {
        let controllers = clamp_u32(controllers);
        *lock_or_recover(&self.current) = Some(Pending {
            game_id: game_id.to_string(),
            launch_option: clamp_u32(option.unwrap_or(0).saturating_add(1)),
            controllers_at_start: controllers,
            controllers_max: controllers,
            session_id,
            tries: Vec::new(),
        });
    }

    /// `game_id` was closed after `duration_secs` to be started again: the
    /// session goes on.
    pub fn carry_over(&self, game_id: &str, duration_secs: u64) {
        if let Some(p) = lock_or_recover(&self.current)
            .as_mut()
            .filter(|p| p.game_id == game_id)
        {
            p.tries.push(duration_secs);
        }
    }

    /// The 1-based launch option of the launch in progress, if it is `game_id`'s.
    pub fn launch_option_of(&self, game_id: &str) -> Option<u32> {
        lock_or_recover(&self.current)
            .as_ref()
            .filter(|p| p.game_id == game_id)
            .map(|p| p.launch_option)
    }

    pub fn observe_controllers(&self, count: usize) {
        if let Some(p) = lock_or_recover(&self.current).as_mut() {
            p.controllers_max = p.controllers_max.max(clamp_u32(count));
        }
    }

    /// The session of `game_id` ended after `duration_secs` of play since it was
    /// last started. Returns
    /// `None` for a session that never really started (cancelled during
    /// Steam discovery, or exited within the first second) or that doesn't
    /// match the launch we recorded.
    pub fn finish(
        &self,
        game_id: &str,
        duration_secs: u64,
        ended_at: chrono::DateTime<chrono::Utc>,
    ) -> Option<SessionRecord> {
        let pending = lock_or_recover(&self.current).take()?;
        let mut tries = pending.tries;
        // Zero: the restarted game never came up, or was gone at once.
        if duration_secs > 0 {
            tries.push(duration_secs);
        }
        let duration_secs = tries.iter().fold(0, |sum: u64, t| sum.saturating_add(*t));
        if pending.game_id != game_id || duration_secs == 0 || game_id.is_empty() {
            return None;
        }
        let started_at =
            ended_at - chrono::Duration::seconds(i64::try_from(duration_secs).unwrap_or(i64::MAX));
        let iso = |t: chrono::DateTime<chrono::Utc>| {
            t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
        };
        Some(SessionRecord {
            id: uuid::Uuid::new_v4().to_string(),
            game_id: pending.game_id,
            launch_option: pending.launch_option,
            started_at: iso(started_at),
            ended_at: iso(ended_at),
            duration_secs,
            controllers_at_start: pending.controllers_at_start,
            controllers_max: pending.controllers_max,
            revision: lock_or_recover(&self.revision).clone(),
            session_id: pending.session_id,
            tries,
        })
    }
}

/// Sessions not yet accepted by the server.
pub type Outbox = JsonlOutbox<SessionRecord>;

impl OutboxRecord for SessionRecord {
    fn record_id(&self) -> &str {
        &self.id
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn record(id: &str) -> SessionRecord {
        SessionRecord {
            id: id.into(),
            game_id: "celeste".into(),
            launch_option: 1,
            started_at: "2026-10-23T19:00:00.000Z".into(),
            ended_at: "2026-10-23T19:24:10.000Z".into(),
            duration_secs: 1450,
            controllers_at_start: 2,
            controllers_max: 3,
            revision: Some("r1".into()),
            session_id: None,
            tries: vec![1450],
        }
    }

    // REMOTE-05: outbox append / ack.
    #[test]
    fn outbox_appends_and_acks_only_accepted_ids() {
        let dir = tempfile::TempDir::new().unwrap();
        let ob = Outbox::new(dir.path().join("remote/sessions.jsonl"));
        assert!(ob.pending(10).unwrap().is_empty());
        ob.append(&record("a")).unwrap();
        ob.append(&record("b")).unwrap();
        ob.append(&record("c")).unwrap();
        assert_eq!(ob.len(), 3);

        let batch = ob.pending(2).unwrap();
        assert_eq!(
            batch.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["a", "b"]
        );
        // A session finished while the upload was in flight.
        ob.append(&record("d")).unwrap();
        ob.ack(&batch.iter().map(|r| r.id.clone()).collect())
            .unwrap();
        let left: Vec<_> = ob.pending(10).unwrap().into_iter().map(|r| r.id).collect();
        assert_eq!(left, ["c", "d"]);

        ob.ack(&left.into_iter().collect()).unwrap();
        assert_eq!(ob.len(), 0);
        assert!(!dir.path().join("remote/sessions.jsonl").exists());
    }

    #[test]
    fn outbox_survives_a_torn_last_line() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("sessions.jsonl");
        let ob = Outbox::new(path.clone());
        ob.append(&record("a")).unwrap();
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        f.write_all(br#"{"id":"torn","gam"#).unwrap();
        drop(f);
        ob.append(&record("b")).unwrap();
        let ids: Vec<_> = ob.pending(10).unwrap().into_iter().map(|r| r.id).collect();
        assert_eq!(ids, ["a", "b"]);
    }

    #[test]
    fn session_record_uses_protocol_field_names() {
        let v = serde_json::to_value(record("a")).unwrap();
        for key in [
            "id",
            "gameId",
            "launchOption",
            "startedAt",
            "endedAt",
            "durationSecs",
            "controllersAtStart",
            "controllersMax",
            "revision",
            "sessionId",
            "tries",
        ] {
            assert!(v.get(key).is_some(), "missing {key}");
        }
        assert!(v["sessionId"].is_null(), "guests send null");
    }

    #[test]
    fn outbox_lines_from_before_players_still_parse() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("sessions.jsonl");
        std::fs::write(
            &path,
            r#"{"id":"old","gameId":"celeste","launchOption":1,"startedAt":"2026-10-23T19:00:00.000Z","endedAt":"2026-10-23T19:24:10.000Z","durationSecs":1450,"controllersAtStart":2,"controllersMax":3,"revision":null}
"#,
        )
        .unwrap();
        let ob = Outbox::new(path);
        ob.append(&SessionRecord {
            session_id: Some("0b5d".into()),
            ..record("new")
        })
        .unwrap();
        let pending = ob.pending(10).unwrap();
        assert_eq!(pending.len(), 2);
        assert_eq!(pending[0].session_id, None);
        assert!(pending[0].tries.is_empty());
        assert_eq!(pending[1].session_id.as_deref(), Some("0b5d"));
    }

    #[test]
    fn tracker_builds_a_consistent_record() {
        let t = SessionTracker::new(Some("rev".into()));
        t.begin("celeste", Some(1), 2, Some("player-session".into()));
        assert_eq!(t.launch_option_of("celeste"), Some(2));
        assert_eq!(t.launch_option_of("other"), None);
        t.observe_controllers(4);
        t.observe_controllers(1);
        let end = chrono::DateTime::parse_from_rfc3339("2026-10-23T19:24:10Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        let r = t.finish("celeste", 1450, end).unwrap();
        assert_eq!(r.launch_option, 2);
        assert_eq!(r.controllers_at_start, 2);
        assert_eq!(r.controllers_max, 4);
        assert_eq!(r.tries, [1450]);
        assert_eq!(r.started_at, "2026-10-23T19:00:00.000Z");
        assert_eq!(r.ended_at, "2026-10-23T19:24:10.000Z");
        assert_eq!(r.revision.as_deref(), Some("rev"));
        assert_eq!(r.session_id.as_deref(), Some("player-session"));
        assert_eq!(uuid::Uuid::parse_str(&r.id).unwrap().get_version_num(), 4);
        // Consumed.
        assert!(t.finish("celeste", 10, end).is_none());
    }

    #[test]
    fn a_restarted_game_stays_one_session() {
        let t = SessionTracker::new(None);
        t.begin("celeste", Some(1), 1, Some("player-session".into()));
        t.carry_over("celeste", 40);
        t.observe_controllers(2);
        t.carry_over("celeste", 20);
        t.carry_over("other", 1000);
        let end = chrono::DateTime::parse_from_rfc3339("2026-10-23T19:24:10Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        let r = t.finish("celeste", 10, end).unwrap();
        assert_eq!((r.duration_secs, r.launch_option), (70, 2));
        assert_eq!(r.tries, [40, 20, 10]);
        assert_eq!((r.controllers_at_start, r.controllers_max), (1, 2));
        assert_eq!(r.started_at, "2026-10-23T19:23:00.000Z");
        assert_eq!(r.session_id.as_deref(), Some("player-session"));

        t.begin("celeste", None, 1, None);
        t.carry_over("celeste", 5);
        let r = t.finish("celeste", 0, end).unwrap();
        assert_eq!(r.duration_secs, 5, "it never came back up");
        assert_eq!(r.tries, [5], "so that was no restart");

        t.carry_over("celeste", 5);
        assert!(
            t.finish("celeste", 5, end).is_none(),
            "nothing to go on with"
        );
    }

    #[test]
    fn tracker_skips_sessions_that_never_started_or_dont_match() {
        let t = SessionTracker::new(None);
        let now = chrono::Utc::now();
        assert!(t.finish("g", 10, now).is_none(), "no launch recorded");
        t.begin("g", None, 1, None);
        assert!(t.finish("g", 0, now).is_none(), "zero-length session");
        t.begin("g", None, 1, None);
        assert!(t.finish("other", 10, now).is_none());
        t.begin("g", None, 1, None);
        assert_eq!(t.finish("g", 10, now).unwrap().launch_option, 1);
    }
}
