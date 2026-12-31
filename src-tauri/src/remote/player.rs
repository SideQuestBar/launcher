// SPDX-License-Identifier: GPL-3.0-or-later
//! The player signed in on this station (`remote.player`).
//!
//! Players sign in by scanning a QR code: the frontend asks for a login
//! ([`Players::login_start`]), shows its URL, and polls it
//! ([`Players::login_poll`]) until the player approved it on their phone.
//! The resulting player token is kept here and in `<appdata>/remote/player.json`
//! (`0600`, so a quick launcher restart resumes the session); it never
//! reaches the frontend. The `remote-player` thread calls `GET /player` every
//! minute as the heartbeat the platform expects, keeps the favourites fresh,
//! and signs the player out locally once the platform reports the session
//! ended (ended from the website, expired, timed out).
//!
//! What hangs off a session: the `sessionId` of game sessions, screenshots
//! ([`super::screenshots`]) and memory cards ([`super::saves`]).

use super::client::{ApiError, StationClient};
use super::model::{now_iso, read_json, remove_file_durable, RemotePaths};
use super::saves::{FileSource, FileTarget, SaveKind, SaveOwner, SavedSlot, Saves};
use super::uploads::{PlayerEventKind, SaveFile, Uploads};
use crate::config::PlayerConfig;
use crate::memory_cards::{Emulator, MemoryCards, PERSONAL_SLOT};
use crate::types::LauncherError;
use crate::util::lock_or_recover;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const HEARTBEAT_EVERY: Duration = Duration::from_secs(60);

/// One press of the Share button can arrive twice (controller + keyboard
/// shortcut, key repeat); one screenshot per this interval.
const SCREENSHOT_DEBOUNCE: Duration = Duration::from_millis(1500);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerInfo {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub image: Option<String>,
}

/// `POST /player/logins` response; handed to the frontend as is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginStart {
    pub id: String,
    pub code: String,
    pub url: String,
    pub expires_at: String,
    pub poll_interval_secs: u64,
}

/// `GET /player/logins/{id}` response.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "status", rename_all = "lowercase")]
pub enum LoginPoll {
    Pending,
    Expired,
    Cancelled,
    Claimed,
    #[serde(rename_all = "camelCase")]
    Approved {
        token: String,
        session_id: String,
        player: PlayerInfo,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSave {
    pub game: String,
    /// 1; a platform that predates one save per game may name others.
    #[serde(default)]
    pub slot: u64,
    pub emulator: String,
    pub version: u64,
    #[serde(default)]
    pub updated_at: Option<String>,
    pub files: Vec<SaveFile>,
}

/// A game in the player's statistics. `title` comes from the platform: the
/// station may not have the game.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayedGame {
    pub game: String,
    pub title: String,
    #[serde(default)]
    pub ended_at: Option<String>,
    pub playtime_secs: u64,
}

/// The player's all-time play on every station, for the account panel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerStats {
    pub playtime_secs: u64,
    pub sessions: u64,
    pub games: u64,
    #[serde(default)]
    pub last_played: Option<PlayedGame>,
    #[serde(default)]
    pub most_played: Option<PlayedGame>,
    /// Package id → seconds, for the games they played. `None` from a platform
    /// that predates it.
    #[serde(default)]
    pub playtime_by_game: Option<BTreeMap<String, u64>>,
}

/// `GET /player` response.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerState {
    pub session_id: String,
    pub player: PlayerInfo,
    #[serde(default)]
    pub favorites: Vec<String>,
    #[serde(default)]
    pub saves: Vec<RemoteSave>,
    /// Absent from a platform that predates it.
    #[serde(default)]
    pub stats: Option<PlayerStats>,
    /// The preview packages this player may see here (admins); absent from
    /// a platform that predates previews.
    #[serde(default)]
    pub previews: Vec<String>,
}

/// `<appdata>/remote/player.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredSession {
    token: String,
    session_id: String,
    player: PlayerInfo,
}

/// A game the player has a save of, as the launch-options picker shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveSummary {
    pub game: String,
    pub updated_at: Option<String>,
}

fn save_summaries(saves: &[RemoteSave]) -> Vec<SaveSummary> {
    saves
        .iter()
        .filter(|s| s.slot == u64::from(PERSONAL_SLOT))
        .map(|s| SaveSummary {
            game: s.game.clone(),
            updated_at: s.updated_at.clone(),
        })
        .collect()
}

/// The platform's list, except for the games in `pending`: what it doesn't
/// have yet is only known here.
fn merge_saves(
    remote: Vec<SaveSummary>,
    local: &[SaveSummary],
    pending: &HashSet<String>,
) -> Vec<SaveSummary> {
    let here = |game: &str| {
        let kept = pending.contains(game);
        local.iter().find(|s| kept && s.game == game)
    };
    let mut saves: Vec<SaveSummary> = remote
        .into_iter()
        .map(|s| here(&s.game).cloned().unwrap_or(s))
        .collect();
    for save in local.iter().filter(|s| pending.contains(&s.game)) {
        if !saves.iter().any(|s| s.game == save.game) {
            saves.push(save.clone());
        }
    }
    saves
}

/// What the frontend sees: `player_changed` payload and `get_player_state`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerEvent {
    pub player: Option<PlayerInfo>,
    pub favorites: Vec<String>,
    /// The games the player has a save of.
    pub saves: Vec<SaveSummary>,
    /// `None` until the first heartbeat answered, and for guests.
    pub stats: Option<PlayerStats>,
    /// Preview packages the player may see and launch ([`PlayerState::previews`]).
    pub previews: Vec<String>,
    /// Why the player was signed out (`user`, `idle`, `replaced`, `web`,
    /// `expired`, …); `None` otherwise.
    pub reason: Option<String>,
}

struct Active {
    stored: StoredSession,
    favorites: Vec<String>,
    saves: Vec<SaveSummary>,
    stats: Option<PlayerStats>,
    previews: Vec<String>,
}

enum Cmd {
    /// Heartbeat now.
    Refresh,
}

type Emit = Box<dyn Fn(&PlayerEvent) + Send + Sync>;

pub struct Players {
    cfg: PlayerConfig,
    paths: RemotePaths,
    client: StationClient,
    active: Mutex<Option<Active>>,
    saves: Arc<Saves>,
    uploads: Arc<Uploads>,
    tx: Mutex<Option<Sender<Cmd>>>,
    emit: Emit,
    last_screenshot: Mutex<Option<Instant>>,
}

/// Writes `bytes` readable by the owner only (temp file + rename).
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;
    let tmp = parent.join(".player.json.tmp");
    {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}

impl Players {
    /// `personal_games`: installed games that keep a player's progress, and how.
    pub fn new(
        cfg: PlayerConfig,
        paths: RemotePaths,
        client: StationClient,
        cards: Arc<MemoryCards>,
        personal_games: HashMap<String, SaveKind>,
        emit: Emit,
    ) -> Arc<Self> {
        let uploads = Uploads::new(&paths);
        let saves = Saves::new(
            paths.clone(),
            cfg.cloud_saves,
            Arc::clone(&uploads),
            cards,
            personal_games,
        );
        uploads.set_versions(saves.clone());
        saves.set_client(client.clone());
        Arc::new(Self {
            cfg,
            paths,
            client,
            active: Mutex::new(None),
            saves,
            uploads,
            tx: Mutex::new(None),
            emit,
            last_screenshot: Mutex::new(None),
        })
    }

    /// Resumes a stored session and spawns the `remote-player` and
    /// `remote-uploads` threads.
    pub fn start(self: &Arc<Self>) {
        // Before a sign-out sweep could remove the cards of a game that was
        // still running when the launcher stopped.
        self.saves.recover();
        super::screenshots::remove_leftovers(&self.paths.screenshots_dir());
        match read_json::<StoredSession>(&self.paths.player_json()) {
            Ok(Some(stored)) => {
                log::info!(
                    "remote: resuming the session of player {}",
                    stored.player.id
                );
                self.saves.set_player(Some(&stored.player.id));
                *lock_or_recover(&self.active) = Some(Active {
                    stored,
                    favorites: Vec::new(),
                    saves: Vec::new(),
                    stats: None,
                    previews: Vec::new(),
                });
            }
            Ok(None) => self.saves.set_player(None),
            Err(e) => {
                log::warn!("remote: {e} - nobody is signed in");
                let _ = remove_file_durable(&self.paths.player_json());
                self.saves.set_player(None);
            }
        }
        let (tx, rx) = mpsc::channel();
        *lock_or_recover(&self.tx) = Some(tx.clone());
        self.uploads.on_save_sent(Box::new(move || {
            let _ = tx.send(Cmd::Refresh);
        }));
        self.uploads.start(self.client.clone());
        let me = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("remote-player".into())
            .spawn(move || me.run(rx));
        if let Err(e) = spawned {
            log::error!("remote: cannot spawn the player thread: {e}");
        }
        if self.signed_in() {
            self.send(Cmd::Refresh);
        }
    }

    /// Reloads the signed-in player's state (favourites, stats) now rather
    /// than at the next heartbeat.
    pub fn refresh(&self) {
        if self.signed_in() {
            self.send(Cmd::Refresh);
        }
    }

    /// [`Players::refresh`] on the platform's request (MQTT
    /// `cmd/refresh_player`: the player changed something on the website).
    /// With `session`, only when that session is still the active one. `false`
    /// when there was nothing to refresh.
    pub fn refresh_remote(&self, session: Option<&str>) -> bool {
        let Some(active) = self.session_id() else {
            return false;
        };
        if session.is_some_and(|wanted| wanted != active) {
            return false;
        }
        self.send(Cmd::Refresh);
        true
    }

    fn send(&self, cmd: Cmd) {
        if let Some(tx) = lock_or_recover(&self.tx).as_ref() {
            let _ = tx.send(cmd);
        }
    }

    fn run(&self, rx: mpsc::Receiver<Cmd>) {
        let mut failing = false;
        loop {
            match rx.recv_timeout(HEARTBEAT_EVERY) {
                Ok(Cmd::Refresh) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            self.heartbeat(&mut failing);
        }
    }

    fn token(&self) -> Option<(String, String)> {
        lock_or_recover(&self.active)
            .as_ref()
            .map(|a| (a.stored.token.clone(), a.stored.session_id.clone()))
    }

    fn heartbeat(&self, failing: &mut bool) {
        let Some((token, session_id)) = self.token() else {
            return;
        };
        // A save that is waiting to upload before the platform is asked, or
        // was queued while it answered, isn't in that answer.
        let mut pending = self.pending_saves();
        match self.client.player(&token) {
            Ok(state) => {
                pending.extend(self.pending_saves());
                if *failing {
                    log::info!("remote: player heartbeat recovered");
                }
                *failing = false;
                let (changed, saves_changed) = {
                    let mut active = lock_or_recover(&self.active);
                    match active.as_mut() {
                        Some(a) if a.stored.session_id == session_id => {
                            let saves =
                                merge_saves(save_summaries(&state.saves), &a.saves, &pending);
                            let saves_changed = a.saves != saves;
                            let changed = a.favorites != state.favorites
                                || a.stored.player != state.player
                                || a.stats != state.stats
                                || a.previews != state.previews
                                || saves_changed;
                            a.stats = state.stats.clone();
                            a.previews = state.previews.clone();
                            a.favorites = state.favorites.clone();
                            a.stored.player = state.player.clone();
                            a.saves = saves;
                            (changed, saves_changed)
                        }
                        _ => return,
                    }
                };
                if changed {
                    self.persist();
                    (self.emit)(&self.snapshot_event(None));
                }
                if saves_changed {
                    self.saves.forget_outdated(&state);
                }
            }
            Err(ApiError::PlayerSessionEnded(reason)) => {
                self.end_local(&session_id, reason.as_deref().unwrap_or("ended"));
            }
            Err(e) => {
                if !*failing {
                    log::warn!("remote: player heartbeat failed: {e}");
                }
                *failing = true;
            }
        }
    }

    /// The games of which the signed-in player's save still has to upload.
    fn pending_saves(&self) -> HashSet<String> {
        let player = lock_or_recover(&self.active)
            .as_ref()
            .map(|a| a.stored.player.id.clone());
        player
            .map(|id| self.uploads.games_with_pending_save(&id))
            .unwrap_or_default()
    }

    /// Writes `player.json` while holding `active`: a sign-out removes the
    /// file under the same lock, so a write can't bring a session back that
    /// just ended.
    fn persist(&self) {
        let active = lock_or_recover(&self.active);
        let Some(a) = active.as_ref() else {
            return;
        };
        let written = serde_json::to_vec_pretty(&a.stored)
            .map_err(std::io::Error::other)
            .and_then(|json| write_private(&self.paths.player_json(), &json));
        if let Err(e) = written {
            log::warn!("remote: cannot store the player session: {e}");
        }
    }

    fn snapshot_event(&self, reason: Option<&str>) -> PlayerEvent {
        let active = lock_or_recover(&self.active);
        PlayerEvent {
            player: active.as_ref().map(|a| a.stored.player.clone()),
            favorites: active
                .as_ref()
                .map(|a| a.favorites.clone())
                .unwrap_or_default(),
            saves: active.as_ref().map(|a| a.saves.clone()).unwrap_or_default(),
            stats: active.as_ref().and_then(|a| a.stats.clone()),
            previews: active
                .as_ref()
                .map(|a| a.previews.clone())
                .unwrap_or_default(),
            reason: reason.map(String::from),
        }
    }

    pub fn state(&self) -> PlayerEvent {
        self.snapshot_event(None)
    }

    pub fn config(&self) -> &PlayerConfig {
        &self.cfg
    }

    pub fn signed_in(&self) -> bool {
        lock_or_recover(&self.active).is_some()
    }

    /// Whether the signed-in player may see and launch preview `game`.
    pub fn may_preview(&self, game: &str) -> bool {
        lock_or_recover(&self.active)
            .as_ref()
            .is_some_and(|a| a.previews.iter().any(|p| p == game))
    }

    /// The active player session id, for the session log.
    pub fn session_id(&self) -> Option<String> {
        lock_or_recover(&self.active)
            .as_ref()
            .map(|a| a.stored.session_id.clone())
    }

    pub fn login_start(&self) -> Result<LoginStart, LauncherError> {
        self.client
            .create_login()
            .map_err(|e| LauncherError::Player(e.to_string()))
    }

    /// Polls login `id`; on approval the player is signed in. Returns the
    /// login status (`pending`, `expired`, `cancelled`, `claimed`, `approved`).
    pub fn login_poll(&self, id: &str) -> Result<&'static str, LauncherError> {
        let poll = self
            .client
            .poll_login(id)
            .map_err(|e| LauncherError::Player(e.to_string()))?;
        Ok(match poll {
            LoginPoll::Pending => "pending",
            LoginPoll::Expired => "expired",
            LoginPoll::Cancelled => "cancelled",
            LoginPoll::Claimed => "claimed",
            LoginPoll::Approved {
                token,
                session_id,
                player,
            } => {
                self.sign_in(StoredSession {
                    token,
                    session_id,
                    player,
                });
                "approved"
            }
        })
    }

    fn sign_in(&self, stored: StoredSession) {
        // By id, never by name: the log files are sent to the platform and
        // outlive the player's account.
        log::info!("remote: player {} signed in", stored.player.id);
        self.saves.set_player(Some(&stored.player.id));
        *lock_or_recover(&self.active) = Some(Active {
            stored,
            favorites: Vec::new(),
            saves: Vec::new(),
            stats: None,
            previews: Vec::new(),
        });
        self.persist();
        (self.emit)(&self.snapshot_event(None));
        self.send(Cmd::Refresh);
    }

    /// Clears the local session if it is still `session_id`.
    fn end_local(&self, session_id: &str, reason: &str) -> bool {
        let ended = {
            let mut active = lock_or_recover(&self.active);
            let ended = match active.as_ref() {
                Some(a) if a.stored.session_id == session_id => active.take(),
                _ => None,
            };
            // Still under the lock, see `persist`.
            if ended.is_some() {
                if let Err(e) = remove_file_durable(&self.paths.player_json()) {
                    log::warn!("remote: cannot remove the stored player session: {e}");
                }
            }
            ended
        };
        let Some(ended) = ended else {
            return false;
        };
        log::info!(
            "remote: player {} signed out ({reason})",
            ended.stored.player.id
        );
        self.saves.set_player(None);
        (self.emit)(&self.snapshot_event(Some(reason)));
        true
    }

    /// Signs the player out (`user` or `idle`) here and on the platform.
    pub fn sign_out(&self, reason: &str) {
        let Some((token, session_id)) = self.token() else {
            return;
        };
        if !self.end_local(&session_id, reason) {
            return;
        }
        let client = self.client.clone();
        let reason = reason.to_string();
        // The platform also ends a session that stops sending heartbeats, so
        // a failed logout is only logged.
        std::thread::spawn(move || {
            if let Err(e) = client.logout(&token, &reason) {
                log::warn!("remote: sign-out not confirmed by the platform: {e}");
            }
        });
    }

    /// Signs the player out on someone else's request (MQTT `cmd/sign_out`).
    /// With `session` - the platform naming the session the player ended on
    /// the website - only that session is ended, and the station says so;
    /// without, whoever is signed in is ("you were signed out"). `false` when
    /// there was nobody to sign out.
    pub fn sign_out_remote(&self, session: Option<&str>) -> bool {
        let Some((token, session_id)) = self.token() else {
            return false;
        };
        if session.is_some_and(|wanted| wanted != session_id) {
            return false;
        }
        let reason = if session.is_some() { "web" } else { "remote" };
        if !self.end_local(&session_id, reason) {
            return false;
        }
        let client = self.client.clone();
        // The platform only knows the player's own reasons (and has already
        // ended a session it named: the call is idempotent).
        std::thread::spawn(move || {
            if let Err(e) = client.logout(&token, "user") {
                log::warn!("remote: sign-out not confirmed by the platform: {e}");
            }
        });
        true
    }

    /// The game API token for a launch of `game` (0-based `option`): the
    /// signed-in player's, or a guest's. `None` when the platform has none to
    /// give (not its package, unreachable, …): the game starts without one.
    /// Logs at most at warn level - it runs on a launch path.
    pub fn game_token(&self, game: &str, option: usize) -> Option<super::game_api::GameToken> {
        let active = self.token();
        let player = active.as_ref().map(|(token, _)| token.as_str());
        match self.client.game_token(player, game, option + 1) {
            Ok(Some(token)) => Some(token),
            Ok(None) => {
                log::info!("remote: '{game}' is not a platform game - started without a token");
                None
            }
            Err(ApiError::PlayerSessionEnded(reason)) => {
                if let Some((_, session_id)) = &active {
                    self.end_local(session_id, reason.as_deref().unwrap_or("ended"));
                }
                log::info!("remote: player session ended - '{game}' started without a token");
                None
            }
            Err(e) => {
                log::warn!("remote: no game API token for '{game}': {e}");
                None
            }
        }
    }

    /// One period of platform leaderboard `id`, with the signed-in player's
    /// rank when somebody is signed in.
    pub fn leaderboard(
        &self,
        id: &str,
        period: Option<&str>,
    ) -> Result<serde_json::Value, LauncherError> {
        let player = self.token().map(|(token, _)| token);
        match self.client.leaderboard(player.as_deref(), id, period, 10) {
            Ok(board) => Ok(board),
            // The heartbeat signs the player out; a guest's view still works.
            Err(ApiError::PlayerSessionEnded(_)) => self
                .client
                .leaderboard(None, id, period, 10)
                .map_err(|e| LauncherError::Player(e.to_string())),
            Err(e) => Err(LauncherError::Player(e.to_string())),
        }
    }

    /// Adds or removes `game` from the favourites; returns the new list, of
    /// whoever is signed in by then.
    pub fn toggle_favorite(&self, game: &str) -> Result<Vec<String>, LauncherError> {
        let Some((token, session_id)) = self.token() else {
            return Err(LauncherError::Player("nobody is signed in".into()));
        };
        let on = !lock_or_recover(&self.active)
            .as_ref()
            .is_some_and(|a| a.favorites.iter().any(|f| f == game));
        match self.client.set_favorite(&token, game, on) {
            Ok(favorites) => {
                if let Some(a) = lock_or_recover(&self.active)
                    .as_mut()
                    .filter(|a| a.stored.session_id == session_id)
                {
                    a.favorites = favorites;
                }
                let now = self.snapshot_event(None);
                (self.emit)(&now);
                Ok(now.favorites)
            }
            Err(ApiError::PlayerSessionEnded(reason)) => {
                self.end_local(&session_id, reason.as_deref().unwrap_or("ended"));
                Err(LauncherError::Player("the player session ended".into()))
            }
            Err(e) => Err(LauncherError::Player(e.to_string())),
        }
    }

    /// Right before `game` starts on the signed-in player's own save: mounts
    /// its cards. An error means: don't launch.
    pub fn prepare_personal(&self, game: &str, emulator: Emulator) -> Result<(), LauncherError> {
        let owner = lock_or_recover(&self.active).as_ref().map(|a| {
            (
                a.stored.player.id.clone(),
                a.stored.session_id.clone(),
                a.stored.token.clone(),
            )
        });
        let Some((player_id, session_id, token)) = owner else {
            return Err(LauncherError::SavesUnavailable(
                "sign in to play on your own memory cards".into(),
            ));
        };
        let owner = SaveOwner {
            player_id: &player_id,
            session_id: &session_id,
            token: &token,
        };
        self.saves
            .prepare(&self.client, owner, game, emulator, PERSONAL_SLOT)
            .map_err(|e| {
                log::warn!("remote: not launching '{game}' on the player's save: {e}");
                LauncherError::SavesUnavailable(e)
            })
    }

    /// Whether a launch now can read and write a player's own save.
    pub fn keeps_progress(&self) -> bool {
        self.signed_in() && self.saves.cloud_saves()
    }

    /// The store of player saves, which also places presets and new games.
    pub fn saves(&self) -> &Arc<Saves> {
        &self.saves
    }

    /// Right before `game` starts: puts `source` in place of the station's
    /// save files, as the signed-in player's save. An error means: don't
    /// launch.
    pub fn prepare_files(
        &self,
        game: &str,
        target: FileTarget,
        source: FileSource<'_>,
    ) -> Result<(), LauncherError> {
        let owner = lock_or_recover(&self.active).as_ref().map(|a| {
            (
                a.stored.player.id.clone(),
                a.stored.session_id.clone(),
                a.stored.token.clone(),
            )
        });
        let owner = owner.as_ref().filter(|_| self.saves.cloud_saves()).map(
            |(player_id, session_id, token)| {
                (
                    &self.client,
                    SaveOwner {
                        player_id,
                        session_id,
                        token,
                    },
                )
            },
        );
        self.saves
            .prepare_files(owner, game, target, source)
            .map_err(|e| {
                log::warn!("remote: not launching '{game}' without the player's save: {e}");
                LauncherError::SavesUnavailable(e)
            })
    }

    /// The launch [`Players::prepare_personal`] ran for failed.
    pub fn launch_failed(&self) {
        self.saves.abort();
    }

    /// The game exited. `true` when the signed-in player got further.
    ///
    /// The frontend is told at once that there is a save, and the platform is
    /// asked for the player's state now rather than at the next heartbeat. It
    /// can't have the save yet: that is still uploading, and once it is there
    /// the platform is asked again ([`Uploads::on_save_sent`]).
    pub fn session_ended(&self, game: &str) -> bool {
        let saved = self.saves.finish(game);
        let shown = saved.is_some_and(|saved| self.show_saved(game, &saved));
        self.refresh();
        shown
    }

    /// Lists the save `saved` of `game` as of now, if it is the signed-in
    /// player's.
    fn show_saved(&self, game: &str, saved: &SavedSlot) -> bool {
        {
            let mut active = lock_or_recover(&self.active);
            let Some(a) = active
                .as_mut()
                .filter(|a| a.stored.player.id == saved.player_id && saved.slot == PERSONAL_SLOT)
            else {
                return false;
            };
            a.saves.retain(|s| s.game != game);
            a.saves.push(SaveSummary {
                game: game.to_string(),
                updated_at: Some(now_iso()),
            });
        }
        (self.emit)(&self.snapshot_event(None));
        true
    }

    /// The easter egg was found on the station itself. The platform is told
    /// who found it; for a guest there is nothing to tell.
    pub fn easter_egg_found(&self) {
        let Some(session_id) = self.session_id() else {
            return;
        };
        let queued = self
            .uploads
            .enqueue_event(&session_id, PlayerEventKind::EasterEgg, now_iso());
        if let Err(e) = queued {
            log::warn!("remote: {e}");
        }
    }

    /// The screenshot button was pressed during `game`. With a player signed
    /// in, takes the screenshot in the background and queues it for their
    /// profile; `done` is told how it went (feedback for the player).
    pub fn screenshot(
        self: &Arc<Self>,
        game: &str,
        done: Box<dyn FnOnce(ScreenshotOutcome) + Send>,
    ) {
        {
            let mut last = lock_or_recover(&self.last_screenshot);
            if last.is_some_and(|t| t.elapsed() < SCREENSHOT_DEBOUNCE) {
                return;
            }
            *last = Some(Instant::now());
        }
        // A screenshot belongs to a profile: without one nothing is captured.
        let Some(session_id) = self.session_id() else {
            log::info!("remote: screenshot not taken - nobody is signed in");
            done(ScreenshotOutcome::SignInNeeded);
            return;
        };
        let me = Arc::clone(self);
        let game = game.to_string();
        std::thread::spawn(move || {
            // The toast of the previous screenshot must not be in this one.
            if crate::toast::dismiss() {
                std::thread::sleep(crate::toast::DISMISS_SETTLE);
            }
            let taken_at = now_iso();
            let file = match super::screenshots::capture(
                &me.cfg.screenshot_command,
                &me.paths.screenshots_dir(),
            ) {
                Ok(f) => f,
                Err(e) => {
                    log::warn!("remote: screenshot failed: {e}");
                    done(ScreenshotOutcome::Failed);
                    return;
                }
            };
            // The capture moves into the upload queue: keep a copy to show.
            let preview = crate::toast::preview_path();
            let preview = std::fs::copy(&file, &preview).is_ok().then_some(preview);
            match me
                .uploads
                .enqueue_screenshot(&file, &session_id, &game, taken_at)
            {
                Ok(()) => {
                    log::info!("remote: screenshot of '{game}' taken");
                    done(ScreenshotOutcome::Saved(preview));
                }
                Err(e) => {
                    log::warn!("remote: {e}");
                    // Not queued: nothing else would ever remove it.
                    let _ = std::fs::remove_file(&file);
                    done(ScreenshotOutcome::Failed);
                }
            }
        });
    }
}

/// How a press of the screenshot button ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScreenshotOutcome {
    /// Queued for the player's profile; a copy of the picture, to show.
    Saved(Option<std::path::PathBuf>),
    /// Nobody is signed in: nothing was captured.
    SignInNeeded,
    /// The capture command failed, or the upload queue is full.
    Failed,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_poll_statuses_parse() {
        let parse = |s: &str| serde_json::from_str::<LoginPoll>(s).unwrap();
        assert_eq!(parse(r#"{"status":"pending"}"#), LoginPoll::Pending);
        assert_eq!(parse(r#"{"status":"expired"}"#), LoginPoll::Expired);
        assert_eq!(parse(r#"{"status":"cancelled"}"#), LoginPoll::Cancelled);
        assert_eq!(parse(r#"{"status":"claimed"}"#), LoginPoll::Claimed);
        assert_eq!(
            parse(
                r#"{"status":"approved","token":"sps_x","sessionId":"0b5d","player":{"id":"u1","name":"Ada","image":null}}"#
            ),
            LoginPoll::Approved {
                token: "sps_x".into(),
                session_id: "0b5d".into(),
                player: PlayerInfo {
                    id: "u1".into(),
                    name: "Ada".into(),
                    image: None
                },
            }
        );
    }

    #[test]
    fn player_state_parses_the_protocol_example() {
        let state: PlayerState = serde_json::from_str(
            r#"{
              "sessionId": "0b5d",
              "player": { "id": "u1", "name": "Ada", "image": "https://x/a.png" },
              "favorites": ["celeste", "drunken-fc"],
              "saves": [{
                "game": "ico", "slot": 1, "emulator": "pcsx2", "version": 4,
                "updatedAt": "2026-10-24T21:00:00.000Z",
                "files": [{ "name": "Mcd001.ps2", "sha256": "abc", "size": 8650752 }]
              }],
              "stats": {
                "playtimeSecs": 5400, "sessions": 6, "games": 3,
                "lastPlayed": {
                  "game": "ico", "title": "ICO",
                  "endedAt": "2026-10-24T21:00:00.000Z", "playtimeSecs": 600
                },
                "mostPlayed": { "game": "celeste", "title": "Celeste", "playtimeSecs": 3600 },
                "playtimeByGame": { "celeste": 3600, "ico": 1800 }
              },
              "previews": ["celeste.preview"]
            }"#,
        )
        .unwrap();
        let stats = state.stats.expect("stats");
        assert_eq!(
            (stats.playtime_secs, stats.sessions, stats.games),
            (5400, 6, 3)
        );
        assert_eq!(stats.playtime_by_game.expect("by game")["ico"], 1800);
        let last = stats.last_played.expect("last played");
        assert_eq!((last.title.as_str(), last.playtime_secs), ("ICO", 600));
        assert_eq!(last.ended_at.as_deref(), Some("2026-10-24T21:00:00.000Z"));
        assert_eq!(stats.most_played.expect("most played").ended_at, None);
        assert_eq!(state.favorites, ["celeste", "drunken-fc"]);
        assert_eq!(state.saves[0].slot, 1);
        assert_eq!(state.saves[0].version, 4);
        assert_eq!(state.saves[0].files[0].size, 8_650_752);
        assert_eq!(state.player.image.as_deref(), Some("https://x/a.png"));
        assert_eq!(state.previews, ["celeste.preview"]);
    }

    #[test]
    fn player_state_without_stats_is_an_older_platform() {
        let state: PlayerState = serde_json::from_str(
            r#"{ "sessionId": "0b5d", "player": { "id": "u1", "name": "Ada" } }"#,
        )
        .unwrap();
        assert_eq!(state.stats, None);

        let never_played: PlayerState = serde_json::from_str(
            r#"{
              "sessionId": "0b5d", "player": { "id": "u1", "name": "Ada" },
              "stats": {
                "playtimeSecs": 0, "sessions": 0, "games": 0,
                "lastPlayed": null, "mostPlayed": null
              }
            }"#,
        )
        .unwrap();
        let stats = never_played.stats.expect("stats");
        assert_eq!(stats.last_played, None);
        assert_eq!(stats.playtime_by_game, None);
    }

    #[test]
    fn one_save_per_game_reaches_the_frontend() {
        let save = |slot: u64| RemoteSave {
            game: "ico".into(),
            slot,
            emulator: "pcsx2".into(),
            version: 1,
            updated_at: Some("t".into()),
            files: vec![],
        };
        let summaries = save_summaries(&[save(0), save(1), save(3), save(300)]);
        assert_eq!(summaries.len(), 1);
        let v = serde_json::to_value(&summaries[0]).unwrap();
        assert_eq!(v, serde_json::json!({ "game": "ico", "updatedAt": "t" }));
    }

    #[test]
    fn a_save_that_still_uploads_is_not_taken_back_by_the_platforms_answer() {
        let save = |game: &str, at: &str| SaveSummary {
            game: game.into(),
            updated_at: Some(at.into()),
        };
        let local = [
            save("ico", "now"),
            save("thps4", "now"),
            save("gone", "old"),
        ];
        let pending = HashSet::from(["ico".to_string(), "thps4".to_string()]);
        assert_eq!(
            merge_saves(
                vec![save("ico", "old"), save("celeste", "t")],
                &local,
                &pending
            ),
            [
                save("ico", "now"),
                save("celeste", "t"),
                save("thps4", "now")
            ]
        );
        assert_eq!(
            merge_saves(vec![save("ico", "t")], &local, &HashSet::new()),
            [save("ico", "t")],
            "uploaded: the platform's list again"
        );
    }

    #[test]
    fn login_start_round_trips_for_the_frontend() {
        let start: LoginStart = serde_json::from_str(
            r#"{"id":"7c0e","code":"K7QM-3XWP","url":"https://x/link?code=K7QM3XWP","expiresAt":"t","pollIntervalSecs":2}"#,
        )
        .unwrap();
        let v = serde_json::to_value(&start).unwrap();
        assert_eq!(v["pollIntervalSecs"], 2);
        assert_eq!(v["code"], "K7QM-3XWP");
    }

    #[test]
    fn the_stored_session_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("remote/player.json");
        write_private(&path, b"{}").unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
