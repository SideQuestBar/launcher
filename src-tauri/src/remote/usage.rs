// SPDX-License-Identifier: GPL-3.0-or-later
//! Usage counters: how often things were done on the launcher's own screens
//! (a screen opened, a game looked at, the sign-in panel left again), for the
//! operator's statistics on the platform (`POST /usage`).
//!
//! Counters, not events. The frontend says "one more of this" (`usage_count`,
//! from `src/lib/usage.ts`), and this adds it to the sum of the hour it
//! happened in. A sum has no time of its own inside the hour, no order and no
//! player: nothing here ever sees who is signed in, and nothing here may log,
//! store or send a player's id or name.
//!
//! The sums are kept per hour and sent as they stand, every few minutes, each
//! hour with a random id (`epoch`) made when its first count arrived. The
//! platform keeps the largest sum it was told per counter, hour and epoch, so
//! sending the same hour again - after a lost answer, after days offline - never
//! counts twice. An hour is forgotten once it is over and the platform has it.
//! A launcher that loses its file starts the hour again under a new epoch, and
//! the platform adds the two up.
//!
//! Never in the way: counting is a map lookup under a mutex, the file is
//! written by this module's thread (at most once a minute, and only after a
//! change), a platform that is away costs nothing but memory, and that is
//! bounded ([`MAX_ENTRIES`], oldest hour first). Must not log at error level:
//! that would turn a statistic into an incident.

use super::client::{ApiError, StationClient};
use super::model::write_atomic;
use crate::util::lock_or_recover;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const HOUR_SECS: i64 = 3600;
/// `[a-z0-9_]`, as the platform's list of counters spells them.
pub const MAX_KIND_CHARS: usize = 32;
/// A game's or a category's id, or one word; the platform refuses more.
pub const MAX_DIM_CHARS: usize = 64;
/// Counters kept over all hours: weeks of a busy station that can't reach
/// the platform. Beyond it the oldest hour goes.
pub const MAX_ENTRIES: usize = 5000;
/// The platform takes nothing older, so neither is it kept here.
const MAX_AGE_HOURS: i64 = 24 * 30;
/// What the platform takes in one request.
pub const MAX_BATCH: usize = 500;
/// A sum this large is a bug, not a busy evening.
const MAX_COUNT: u64 = 1_000_000_000;
/// What the frontend may hand over at once.
const MAX_COUNTS_PER_CALL: usize = 1000;

const TICK: Duration = Duration::from_secs(60);
/// Sent every this many ticks, and one tick after the start.
const SEND_EVERY_TICKS: u64 = 5;

/// One "this many more" from the frontend.
#[derive(Debug, Clone, Deserialize)]
pub struct UsageCount {
    pub kind: String,
    #[serde(default)]
    pub dim: String,
    pub n: u64,
}

/// A counter's sum for one hour, as the platform takes it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageEntry {
    /// The start of the hour, UTC (`2026-12-24T15:00:00Z`).
    pub hour: String,
    pub epoch: String,
    pub kind: String,
    pub dim: String,
    pub count: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct SavedHour {
    hour: i64,
    epoch: String,
    /// The platform hasn't got these sums yet.
    unsent: bool,
    counts: Vec<(String, String, u64)>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Saved {
    hours: Vec<SavedHour>,
}

struct Bucket {
    epoch: String,
    counts: BTreeMap<(String, String), u64>,
    /// Goes up with every count; the platform has the sums as of `sent`.
    version: u64,
    sent: u64,
}

#[derive(Default)]
struct State {
    hours: BTreeMap<i64, Bucket>,
    entries: usize,
    /// Changed since the file was written.
    unsaved: bool,
}

/// Which sums a batch held, to tick them off once the platform has them.
pub struct Sent(Vec<(i64, u64)>);

pub struct UsageStore {
    path: PathBuf,
    state: Mutex<State>,
}

fn valid_kind(kind: &str) -> bool {
    !kind.is_empty()
        && kind.len() <= MAX_KIND_CHARS
        && kind
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// A dimension as it is kept: no control characters, at most [`MAX_DIM_CHARS`].
fn clean_dim(dim: &str) -> String {
    dim.chars()
        .filter(|c| !c.is_control())
        .take(MAX_DIM_CHARS)
        .collect()
}

fn hour_of(unix_secs: i64) -> i64 {
    unix_secs - unix_secs.rem_euclid(HOUR_SECS)
}

fn hour_iso(hour: i64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp(hour, 0)
        .unwrap_or_default()
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn new_epoch() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..12].to_string()
}

fn now_unix() -> i64 {
    chrono::Utc::now().timestamp()
}

impl UsageStore {
    /// The store with what an earlier run left in `path`. A file that can't
    /// be read is a few minutes of statistics lost, nothing more.
    pub fn load(path: PathBuf) -> Self {
        let mut state = State::default();
        match std::fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<Saved>(&bytes) {
                Ok(saved) => {
                    for h in saved.hours {
                        let counts: BTreeMap<(String, String), u64> = h
                            .counts
                            .into_iter()
                            .filter(|(kind, _, n)| valid_kind(kind) && *n > 0)
                            .map(|(kind, dim, n)| ((kind, clean_dim(&dim)), n.min(MAX_COUNT)))
                            .collect();
                        if counts.is_empty() || h.hour != hour_of(h.hour) {
                            continue;
                        }
                        state.entries += counts.len();
                        state.hours.insert(
                            h.hour,
                            Bucket {
                                epoch: h.epoch,
                                counts,
                                version: 1,
                                sent: u64::from(!h.unsent),
                            },
                        );
                    }
                }
                Err(e) => log::warn!("remote: the usage counters file is unreadable ({e})"),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => log::warn!("remote: cannot read the usage counters file: {e}"),
        }
        Self {
            path,
            state: Mutex::new(state),
        }
    }

    /// Adds what the frontend counted to the current hour.
    pub fn add_all(&self, counts: &[UsageCount]) {
        let now = now_unix();
        for c in counts.iter().take(MAX_COUNTS_PER_CALL) {
            self.add_at(now, &c.kind, &c.dim, c.n);
        }
    }

    /// `n` more of `kind` / `dim` in the hour of `now` (unix seconds).
    pub fn add_at(&self, now: i64, kind: &str, dim: &str, n: u64) {
        if n == 0 || !valid_kind(kind) {
            return;
        }
        let key = (kind.to_string(), clean_dim(dim));
        let hour = hour_of(now);
        let mut s = lock_or_recover(&self.state);
        let known = s
            .hours
            .get(&hour)
            .is_some_and(|b| b.counts.contains_key(&key));
        if !known {
            // Room for one more: the oldest hours make way, never this one.
            while s.entries >= MAX_ENTRIES {
                let Some(oldest) = s.hours.keys().next().copied().filter(|h| *h != hour) else {
                    return;
                };
                if let Some(gone) = s.hours.remove(&oldest) {
                    s.entries -= gone.counts.len();
                }
            }
            s.entries += 1;
        }
        let bucket = s.hours.entry(hour).or_insert_with(|| Bucket {
            epoch: new_epoch(),
            counts: BTreeMap::new(),
            version: 0,
            sent: 0,
        });
        let sum = bucket.counts.entry(key).or_insert(0);
        *sum = sum.saturating_add(n).min(MAX_COUNT);
        bucket.version += 1;
        s.unsaved = true;
    }

    /// The sums the platform hasn't got as they stand, oldest hour first, and
    /// what to tick off with [`UsageStore::acked`] once it has them.
    pub fn unsent(&self) -> (Vec<UsageEntry>, Sent) {
        let s = lock_or_recover(&self.state);
        let mut entries = Vec::new();
        let mut sent = Vec::new();
        for (hour, bucket) in s.hours.iter().filter(|(_, b)| b.version != b.sent) {
            sent.push((*hour, bucket.version));
            let iso = hour_iso(*hour);
            entries.extend(bucket.counts.iter().map(|((kind, dim), count)| UsageEntry {
                hour: iso.clone(),
                epoch: bucket.epoch.clone(),
                kind: kind.clone(),
                dim: dim.clone(),
                count: *count,
            }));
        }
        (entries, Sent(sent))
    }

    /// The platform has the sums of `sent`. What was counted meanwhile stays
    /// unsent; hours that are over and delivered are forgotten.
    pub fn acked(&self, sent: &Sent, now: i64) {
        let mut s = lock_or_recover(&self.state);
        for (hour, version) in &sent.0 {
            if let Some(bucket) = s.hours.get_mut(hour) {
                bucket.sent = bucket.sent.max(*version);
            }
        }
        s.unsaved = true;
        Self::forget(&mut s, now);
    }

    /// Drops the hours nobody needs any more: over and delivered, or too old
    /// for the platform to take.
    pub fn tidy(&self, now: i64) {
        Self::forget(&mut lock_or_recover(&self.state), now);
    }

    fn forget(s: &mut State, now: i64) {
        let current = hour_of(now);
        let oldest = current - MAX_AGE_HOURS * HOUR_SECS;
        let before = s.hours.len();
        s.hours
            .retain(|hour, b| *hour >= oldest && (*hour >= current || b.version != b.sent));
        if s.hours.len() != before {
            s.entries = s.hours.values().map(|b| b.counts.len()).sum();
            s.unsaved = true;
        }
    }

    /// Writes the sums down if they changed since the last time.
    pub fn save(&self) {
        let saved = {
            let mut s = lock_or_recover(&self.state);
            if !s.unsaved {
                return;
            }
            s.unsaved = false;
            Saved {
                hours: s
                    .hours
                    .iter()
                    .map(|(hour, b)| SavedHour {
                        hour: *hour,
                        epoch: b.epoch.clone(),
                        unsent: b.version != b.sent,
                        counts: b
                            .counts
                            .iter()
                            .map(|((kind, dim), n)| (kind.clone(), dim.clone(), *n))
                            .collect(),
                    })
                    .collect(),
            }
        };
        let written = serde_json::to_vec(&saved)
            .map_err(std::io::Error::other)
            .and_then(|json| {
                if saved.hours.is_empty() {
                    match std::fs::remove_file(&self.path) {
                        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                        _ => Ok(()),
                    }
                } else {
                    write_atomic(&self.path, &json)
                }
            });
        if let Err(e) = written {
            log::warn!("remote: cannot write the usage counters: {e}");
            lock_or_recover(&self.state).unsaved = true;
        }
    }

    #[cfg(test)]
    fn sums(&self) -> Vec<(i64, String, String, u64)> {
        let s = lock_or_recover(&self.state);
        s.hours
            .iter()
            .flat_map(|(hour, b)| {
                b.counts
                    .iter()
                    .map(|((kind, dim), n)| (*hour, kind.clone(), dim.clone(), *n))
            })
            .collect()
    }
}

/// What became of a try to send.
#[derive(Debug, PartialEq)]
enum Outcome {
    /// Delivered, or nothing to deliver.
    Sent,
    /// The platform refused them for good: they are dropped.
    Refused,
    /// Try again later.
    Waiting,
}

/// Sends what the platform hasn't got. `post` is the request, so the rules
/// can be tested without a platform.
fn send(
    store: &UsageStore,
    now: i64,
    post: &mut dyn FnMut(&[UsageEntry]) -> Result<(), ApiError>,
) -> (Outcome, Option<ApiError>) {
    store.tidy(now);
    let (entries, sent) = store.unsent();
    if entries.is_empty() {
        return (Outcome::Sent, None);
    }
    for batch in entries.chunks(MAX_BATCH) {
        match post(batch) {
            Ok(()) => {}
            // It read them and said no: sending them again changes nothing.
            // (A platform that predates the counters answers 404 and may
            // learn about them, so that one waits.)
            Err(e @ ApiError::Status(400 | 413 | 422, _)) => {
                store.acked(&sent, now);
                return (Outcome::Refused, Some(e));
            }
            Err(e) => return (Outcome::Waiting, Some(e)),
        }
    }
    store.acked(&sent, now);
    (Outcome::Sent, None)
}

/// Spawns the `remote-usage` thread: writes the counters down and sends them.
pub fn start(store: Arc<UsageStore>, client: StationClient) {
    let spawned = std::thread::Builder::new()
        .name("remote-usage".into())
        .spawn(move || {
            let mut failing = false;
            let mut ticks = 0u64;
            loop {
                std::thread::sleep(TICK);
                ticks += 1;
                if ticks == 1 || ticks.is_multiple_of(SEND_EVERY_TICKS) {
                    let (outcome, err) =
                        send(&store, now_unix(), &mut |batch| client.post_usage(batch));
                    match (outcome, err) {
                        (Outcome::Sent, _) if failing => {
                            log::info!("remote: usage counters reach the platform again");
                            failing = false;
                        }
                        (Outcome::Refused, Some(e)) => {
                            log::warn!(
                                "remote: the platform refused usage counters ({e}), dropped"
                            );
                        }
                        (Outcome::Waiting, Some(e)) if !failing => {
                            log::warn!("remote: cannot send usage counters: {e}");
                            failing = true;
                        }
                        _ => {}
                    }
                }
                store.save();
            }
        });
    if let Err(e) = spawned {
        log::warn!("remote: cannot spawn the usage counters thread: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-12-24T15:00:00Z.
    const H15: i64 = 1_798_124_400;

    fn store(dir: &tempfile::TempDir) -> UsageStore {
        UsageStore::load(dir.path().join("usage.json"))
    }

    #[test]
    fn counts_add_up_within_their_hour_and_start_again_in_the_next() {
        let dir = tempfile::TempDir::new().unwrap();
        let s = store(&dir);
        s.add_at(H15 + 10, "visit", "", 1);
        s.add_at(H15 + 3599, "visit", "", 2);
        s.add_at(H15 + 3600, "visit", "", 1);
        s.add_at(H15 + 20, "game_view", "celeste", 1);
        assert_eq!(
            s.sums(),
            [
                (H15, "game_view".into(), "celeste".into(), 1),
                (H15, "visit".into(), String::new(), 3),
                (H15 + 3600, "visit".into(), String::new(), 1),
            ]
        );
        let (entries, _) = s.unsent();
        assert_eq!(entries[0].hour, "2026-12-24T15:00:00Z");
        assert_eq!(entries[2].hour, "2026-12-24T16:00:00Z");
        assert_eq!(entries[0].epoch, entries[1].epoch);
        assert_ne!(entries[0].epoch, entries[2].epoch);
        let json = serde_json::to_value(&entries[0]).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "hour": "2026-12-24T15:00:00Z",
                "epoch": entries[0].epoch,
                "kind": "game_view",
                "dim": "celeste",
                "count": 1,
            })
        );
    }

    #[test]
    fn what_is_no_counter_is_not_kept() {
        let dir = tempfile::TempDir::new().unwrap();
        let s = store(&dir);
        s.add_at(H15, "", "", 1);
        s.add_at(H15, "Visit", "", 1);
        s.add_at(H15, "a kind", "", 1);
        s.add_at(H15, &"k".repeat(MAX_KIND_CHARS + 1), "", 1);
        s.add_at(H15, "visit", "", 0);
        assert!(s.sums().is_empty());
        s.add_at(H15, "game_view", &format!("{}\u{0}\n", "é".repeat(100)), 1);
        s.add_at(H15, "visit", "", u64::MAX);
        s.add_at(H15, "visit", "", 5);
        let sums = s.sums();
        assert_eq!(sums[0].2, "é".repeat(MAX_DIM_CHARS));
        assert_eq!(sums[1].3, MAX_COUNT);
    }

    #[test]
    fn a_full_store_drops_its_oldest_hour_never_the_current_one() {
        let dir = tempfile::TempDir::new().unwrap();
        let s = store(&dir);
        s.add_at(H15 - 7200, "visit", "", 1);
        s.add_at(H15 - 3600, "visit", "", 1);
        for i in 0..MAX_ENTRIES + 10 {
            s.add_at(H15, "game_view", &format!("game-{i}"), 1);
        }
        let sums = s.sums();
        assert_eq!(sums.len(), MAX_ENTRIES);
        assert!(sums.iter().all(|(hour, ..)| *hour == H15));
        // Known counters still count when it is full.
        s.add_at(H15, "game_view", "game-0", 4);
        assert!(s
            .sums()
            .contains(&(H15, "game_view".into(), "game-0".into(), 5)));
    }

    #[test]
    fn a_restart_keeps_the_sums_and_their_epoch() {
        let dir = tempfile::TempDir::new().unwrap();
        let s = store(&dir);
        s.add_at(H15, "visit", "", 3);
        s.add_at(H15, "screen_open", "help", 1);
        let epoch = s.unsent().0[0].epoch.clone();
        s.save();
        let again = store(&dir);
        assert_eq!(again.sums(), s.sums());
        assert_eq!(again.unsent().0[0].epoch, epoch);
        again.add_at(H15 + 60, "visit", "", 1);
        assert_eq!(again.unsent().0[1].count, 4);

        std::fs::write(dir.path().join("usage.json"), b"{ not json").unwrap();
        assert!(store(&dir).sums().is_empty());
    }

    #[test]
    fn a_delivered_hour_is_only_forgotten_once_it_is_over() {
        let dir = tempfile::TempDir::new().unwrap();
        let s = store(&dir);
        s.add_at(H15 + 100, "visit", "", 1);
        let posted = std::cell::RefCell::new(Vec::<Vec<UsageEntry>>::new());
        let mut post = |batch: &[UsageEntry]| {
            posted.borrow_mut().push(batch.to_vec());
            Ok(())
        };
        assert_eq!(send(&s, H15 + 200, &mut post).0, Outcome::Sent);
        // Still the same hour: kept, but nothing new to send.
        assert_eq!(s.sums().len(), 1);
        assert_eq!(send(&s, H15 + 300, &mut post).0, Outcome::Sent);
        assert_eq!(posted.borrow().len(), 1);
        // One more in that hour: the whole hour goes again, with its new sum.
        s.add_at(H15 + 400, "visit", "", 1);
        assert_eq!(send(&s, H15 + 500, &mut post).0, Outcome::Sent);
        assert_eq!(posted.borrow().len(), 2);
        assert_eq!(posted.borrow()[1][0].count, 2);
        assert_eq!(posted.borrow()[1][0].epoch, posted.borrow()[0][0].epoch);
        // The hour is over and delivered.
        assert_eq!(send(&s, H15 + 3700, &mut post).0, Outcome::Sent);
        assert!(s.sums().is_empty());
        s.save();
        assert!(!dir.path().join("usage.json").exists());
    }

    #[test]
    fn a_failed_send_keeps_everything_and_what_came_meanwhile() {
        let dir = tempfile::TempDir::new().unwrap();
        let s = store(&dir);
        s.add_at(H15, "visit", "", 1);
        let (outcome, err) = send(&s, H15 + 4000, &mut |_| {
            // Counted while the request was under way.
            s.add_at(H15 + 4000, "visit", "", 1);
            Err(ApiError::Network("unreachable".into()))
        });
        assert_eq!(outcome, Outcome::Waiting);
        assert!(err.is_some());
        assert_eq!(s.sums().len(), 2);
        // A platform that doesn't know the counters yet: they wait for it.
        let (outcome, _) = send(&s, H15 + 4100, &mut |_| {
            Err(ApiError::Status(404, String::new()))
        });
        assert_eq!(outcome, Outcome::Waiting);

        // Delivered, but a count arrived during the request: that hour stays unsent.
        let mut first = true;
        let (outcome, _) = send(&s, H15 + 4200, &mut |_| {
            if first {
                s.add_at(H15 + 4200, "visit", "", 5);
            }
            first = false;
            Ok(())
        });
        assert_eq!(outcome, Outcome::Sent);
        let (entries, _) = s.unsent();
        assert_eq!(entries.len(), 1);
        assert_eq!(
            (entries[0].hour.as_str(), entries[0].count),
            ("2026-12-24T16:00:00Z", 6)
        );
    }

    #[test]
    fn what_the_platform_refuses_for_good_is_dropped() {
        let dir = tempfile::TempDir::new().unwrap();
        let s = store(&dir);
        s.add_at(H15, "visit", "", 1);
        let (outcome, _) = send(&s, H15 + 4000, &mut |_| {
            Err(ApiError::Status(400, "no".into()))
        });
        assert_eq!(outcome, Outcome::Refused);
        assert!(s.sums().is_empty());
    }

    #[test]
    fn hours_too_old_for_the_platform_are_dropped_and_many_go_in_batches() {
        let dir = tempfile::TempDir::new().unwrap();
        let s = store(&dir);
        s.add_at(H15 - (MAX_AGE_HOURS + 1) * HOUR_SECS, "visit", "", 1);
        for i in 0..MAX_BATCH + 20 {
            s.add_at(H15, "game_view", &format!("game-{i}"), 1);
        }
        let mut sizes = Vec::new();
        let (outcome, _) = send(&s, H15 + 10, &mut |batch| {
            sizes.push(batch.len());
            Ok(())
        });
        assert_eq!(outcome, Outcome::Sent);
        assert_eq!(sizes, [MAX_BATCH, 20]);
    }
}
