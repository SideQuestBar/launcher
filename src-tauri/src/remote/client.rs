// SPDX-License-Identifier: GPL-3.0-or-later
//! Blocking HTTP client for the station protocol (`<url>/api/station/v1`).
//!
//! Runs on the remote management thread; every request has a connect timeout
//! and a per-operation timeout (reqwest's blocking client applies it to the
//! response headers and to every body read, so a stalled blob download fails
//! instead of hanging while a large one can still take as long as it needs).
//!
//! The station token is only ever sent as an `Authorization: Bearer` header
//! and never appears in an error message or log line. Redirects are only
//! followed to the platform's own origin ([`same_origin_redirects`]): reqwest
//! drops `Authorization` on a cross-host redirect, but not the player token.

use super::model::Deployment;
use super::player::{LoginPoll, LoginStart, PlayerState};
use super::sessions::SessionRecord;
use super::uploads::{CommonSaveUpload, PlayerEventUpload, SaveFile, SaveUpload, ScreenshotUpload};
use crate::config::RemoteConfig;
use serde::Serialize;
use std::io::{Read, Write};
use std::path::Path;
use std::time::{Duration, Instant};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const IO_TIMEOUT: Duration = Duration::from_secs(30);
/// A deployment manifest is a list of file hashes; anything this large is a
/// misbehaving server, not a game library.
const MAX_JSON_BYTES: u64 = 64 * 1024 * 1024;
/// Server-side cap of `PUT /uploads/{sha256}` and of a save file.
pub const MAX_UPLOAD_BYTES: u64 = 64 * 1024 * 1024;
/// Uploads are a few MB; this leaves room for a slow venue network without
/// letting a stalled transfer hang the queue forever.
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(300);
const PLAYER_TOKEN_HEADER: &str = "x-player-token";
/// A launch waits for its game API token: a dead platform must not hold it up.
const GAME_TOKEN_TIMEOUT: Duration = Duration::from_secs(3);
/// The leaderboard next to a launch option; the panel just stays hidden.
const LEADERBOARD_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, PartialEq)]
pub enum ApiError {
    /// `401`: token unknown or revoked.
    Unauthorized,
    /// `401` with `player_session_ended`: the player's session is over
    /// (signed out, idle, ended from the website, …); carries the reason.
    PlayerSessionEnded(Option<String>),
    /// `409` with `player_session_unknown`: the referenced player session
    /// isn't this station's or is too old (screenshots, game sessions), or no
    /// longer exists - the record can never be stored.
    PlayerSessionUnknown,
    Status(u16, String),
    Network(String),
    Protocol(String),
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ApiError::Unauthorized => write!(f, "station token rejected (401)"),
            ApiError::PlayerSessionEnded(reason) => write!(
                f,
                "player session ended ({})",
                reason.as_deref().unwrap_or("unknown reason")
            ),
            ApiError::PlayerSessionUnknown => write!(f, "player session unknown to the platform"),
            ApiError::Status(code, body) if body.is_empty() => write!(f, "HTTP {code}"),
            ApiError::Status(code, body) => write!(f, "HTTP {code}: {body}"),
            ApiError::Network(e) => write!(f, "network error: {e}"),
            ApiError::Protocol(e) => write!(f, "protocol error: {e}"),
        }
    }
}

/// What a sync needs from the platform. A trait so the staging logic can be
/// tested without a server.
pub trait SyncSource {
    /// `Ok(None)` on `304 Not Modified`.
    fn deployment(&self, if_none_match: Option<&str>) -> Result<Option<Deployment>, ApiError>;
    /// Downloads blob `sha256` into `part`, resuming from the bytes already in
    /// it when the server honours `Range`. `progress` receives the part file's
    /// current length. Returns once `part` holds `size` bytes; the caller
    /// verifies the hash.
    fn fetch_blob(
        &self,
        sha256: &str,
        part: &Path,
        size: u64,
        progress: &mut dyn FnMut(u64),
    ) -> Result<(), ApiError>;
}

/// How long a launch waits for the save it starts on. After that the platform
/// counts as unreachable.
#[derive(Debug, Clone, Copy)]
pub struct LaunchLimits {
    /// For the platform to say which save is the newest.
    pub answer: Duration,
    /// For all of it, the save's files included. They are only loaded when a
    /// game starts, so this leaves room for a slow line.
    pub save: Duration,
}

impl Default for LaunchLimits {
    fn default() -> Self {
        Self {
            answer: Duration::from_secs(8),
            save: Duration::from_secs(60),
        }
    }
}

#[derive(Clone)]
pub struct StationClient {
    http: reqwest::blocking::Client,
    base: String,
    token: String,
    pub launch: LaunchLimits,
}

/// `https://host/prefix/` → `https://host/prefix/api/station/v1`.
pub fn api_base(url: &str) -> Result<String, String> {
    let parsed = url::Url::parse(url.trim()).map_err(|e| format!("remote.url is invalid: {e}"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(format!(
            "remote.url must be http:// or https://, got '{}'",
            parsed.scheme()
        ));
    }
    if parsed.host_str().is_none_or(str::is_empty) {
        return Err("remote.url has no host".into());
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err("remote.url must not have a query or fragment".into());
    }
    let mut base = parsed.to_string();
    while base.ends_with('/') {
        base.pop();
    }
    Ok(format!("{base}/api/station/v1"))
}

fn network(e: reqwest::Error) -> ApiError {
    // `without_url` keeps request URLs (harmless, but noisy) out of the
    // message; the token is a header and never part of it anyway.
    ApiError::Network(e.without_url().to_string())
}

/// `data.code` / `data.reason` of an h3 error body
/// (`{ "statusCode": 401, "data": { "code": "…" } }`).
fn error_code(body: &str) -> (Option<String>, Option<String>) {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return (None, None);
    };
    let field = |k: &str| v["data"][k].as_str().map(String::from);
    (field("code"), field("reason"))
}

fn error_status(resp: reqwest::blocking::Response) -> ApiError {
    let code = resp.status().as_u16();
    let mut body = String::new();
    let _ = resp.take(4096).read_to_string(&mut body);
    match (code, error_code(&body)) {
        (401, (Some(c), reason)) if c == "player_session_ended" => {
            return ApiError::PlayerSessionEnded(reason)
        }
        (401, _) => return ApiError::Unauthorized,
        (409, (Some(c), _)) if c == "player_session_unknown" => {
            return ApiError::PlayerSessionUnknown
        }
        _ => {}
    }
    let body: String = body.chars().filter(|c| !c.is_control()).take(200).collect();
    ApiError::Status(code, body.trim().to_string())
}

/// Percent-encodes a path segment (game slugs are plain already; this keeps
/// a hand-installed package with an odd folder name from breaking the URL).
pub fn path_segment(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for b in raw.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn player_header(token: &str) -> Result<reqwest::header::HeaderValue, ApiError> {
    let mut v = reqwest::header::HeaderValue::from_str(token)
        .map_err(|_| ApiError::Protocol("player token is not a valid header value".into()))?;
    v.set_sensitive(true);
    Ok(v)
}

fn check(resp: reqwest::blocking::Response) -> Result<reqwest::blocking::Response, ApiError> {
    if resp.status().is_success() {
        Ok(resp)
    } else {
        Err(error_status(resp))
    }
}

fn read_json<T: serde::de::DeserializeOwned>(
    resp: reqwest::blocking::Response,
) -> Result<T, ApiError> {
    if resp.content_length().is_some_and(|n| n > MAX_JSON_BYTES) {
        return Err(ApiError::Protocol("response too large".into()));
    }
    let mut buf = Vec::new();
    resp.take(MAX_JSON_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|e| ApiError::Network(e.to_string()))?;
    if buf.len() as u64 > MAX_JSON_BYTES {
        return Err(ApiError::Protocol("response too large".into()));
    }
    serde_json::from_slice(&buf).map_err(|e| ApiError::Protocol(format!("invalid JSON: {e}")))
}

#[derive(serde::Deserialize)]
struct SessionsAccepted {
    accepted: u64,
}

#[derive(serde::Deserialize)]
struct Forgotten {
    forgotten: Vec<String>,
}

/// Follows at most 5 redirects, and only within the origin of the request
/// (same scheme, host and port): `X-Player-Token` must never reach another
/// host. A redirect elsewhere is answered as the 3xx it is.
fn same_origin_redirects() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        let origin = |u: &reqwest::Url| {
            (
                u.scheme().to_string(),
                u.host_str().map(str::to_string),
                u.port_or_known_default(),
            )
        };
        let first = attempt.previous().first().map(origin);
        if attempt.previous().len() > 5 {
            attempt.error("too many redirects")
        } else if first == Some(origin(attempt.url())) {
            attempt.follow()
        } else {
            attempt.stop()
        }
    })
}

/// `PUT /saves/{slug}` and `PUT /common-saves/{slug}` answer the new version.
#[derive(serde::Deserialize)]
struct Version {
    version: u64,
}

/// `GET /common-saves/{slug}` response.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommonSave {
    #[serde(default)]
    pub preset: String,
    /// `0` = never saved.
    pub version: u64,
    #[serde(default)]
    pub updated_at: Option<String>,
    /// `None`: start from the preset in the package (never saved, or reset).
    #[serde(default)]
    pub files: Option<Vec<SaveFile>>,
}

/// Sends `req` and writes the save file it answers into `dest` (truncated
/// first), refusing more than [`MAX_UPLOAD_BYTES`]. Fails when that isn't done
/// at `until`: a launch waits for it.
fn download_save_file(
    req: reqwest::blocking::RequestBuilder,
    sha256: &str,
    dest: &Path,
    until: Instant,
) -> Result<(), ApiError> {
    // Of the whole answer, unlike the client's own timeout.
    let left = until.saturating_duration_since(Instant::now());
    let resp = check(req.timeout(left).send().map_err(network)?)?;
    let io = |e: std::io::Error| ApiError::Network(format!("{}: {e}", dest.display()));
    let mut file = std::fs::File::create(dest).map_err(io)?;
    let copied = std::io::copy(&mut resp.take(MAX_UPLOAD_BYTES + 1), &mut file)
        .map_err(|e| ApiError::Network(e.to_string()))?;
    if copied > MAX_UPLOAD_BYTES {
        return Err(ApiError::Protocol(format!(
            "save file {sha256} is too large"
        )));
    }
    file.sync_all().map_err(io)
}

impl StationClient {
    pub fn new(cfg: &RemoteConfig) -> Result<Self, String> {
        // reqwest is built without a bundled crypto provider (same as
        // tauri-plugin-updater); install aws-lc-rs unless something already did.
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();

        let base = api_base(&cfg.url)?;
        if base.starts_with("http://") {
            log::warn!(
                "remote: remote.url uses plain http:// - the station token and all traffic \
                 are sent unencrypted"
            );
        }
        let mut builder = reqwest::blocking::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(IO_TIMEOUT)
            .redirect(same_origin_redirects())
            .user_agent(format!("SideLauncher/{}", env!("CARGO_PKG_VERSION")));
        if let Some(ca) = cfg.ca_cert.as_deref().filter(|c| !c.trim().is_empty()) {
            let ca_path = crate::config::expand_tilde(ca);
            let pem = std::fs::read(&ca_path)
                .map_err(|e| format!("cannot read remote.caCert '{ca_path}': {e}"))?;
            let certs = reqwest::Certificate::from_pem_bundle(&pem)
                .map_err(|e| format!("remote.caCert '{ca_path}' is not a PEM certificate: {e}"))?;
            if certs.is_empty() {
                return Err(format!("remote.caCert '{ca_path}' contains no certificate"));
            }
            builder = builder.tls_certs_merge(certs);
        }
        let http = builder
            .build()
            .map_err(|e| format!("cannot build HTTP client: {e}"))?;
        Ok(Self {
            http,
            base,
            token: cfg.token.trim().to_string(),
            launch: LaunchLimits::default(),
        })
    }

    fn url(&self, path: &str) -> String {
        format!("{}/{}", self.base, path)
    }

    fn post<T: Serialize + ?Sized>(
        &self,
        path: &str,
        body: &T,
    ) -> Result<reqwest::blocking::Response, ApiError> {
        let resp = self
            .http
            .post(self.url(path))
            .bearer_auth(&self.token)
            .json(body)
            .send()
            .map_err(network)?;
        if !resp.status().is_success() {
            return Err(error_status(resp));
        }
        Ok(resp)
    }

    fn player_request(
        &self,
        method: reqwest::Method,
        path: &str,
        token: &str,
    ) -> Result<reqwest::blocking::RequestBuilder, ApiError> {
        Ok(self
            .http
            .request(method, self.url(path))
            .bearer_auth(&self.token)
            .header(PLAYER_TOKEN_HEADER, player_header(token)?))
    }

    pub fn create_login(&self) -> Result<LoginStart, ApiError> {
        let resp = self
            .http
            .post(self.url("player/logins"))
            .bearer_auth(&self.token)
            .send()
            .map_err(network)?;
        read_json(check(resp)?)
    }

    pub fn poll_login(&self, id: &str) -> Result<LoginPoll, ApiError> {
        let resp = self
            .http
            .get(self.url(&format!("player/logins/{}", path_segment(id))))
            .bearer_auth(&self.token)
            .send()
            .map_err(network)?;
        read_json(check(resp)?)
    }

    /// `GET /player` - the player's state, and the heartbeat.
    pub fn player(&self, token: &str) -> Result<PlayerState, ApiError> {
        self.player_within(token, IO_TIMEOUT)
    }

    /// [`Self::player`] for a launch ([`LaunchLimits::answer`]).
    pub fn player_for_launch(&self, token: &str) -> Result<PlayerState, ApiError> {
        self.player_within(token, self.launch.answer)
    }

    fn player_within(&self, token: &str, timeout: Duration) -> Result<PlayerState, ApiError> {
        let resp = self
            .player_request(reqwest::Method::GET, "player", token)?
            .timeout(timeout)
            .send()
            .map_err(network)?;
        read_json(check(resp)?)
    }

    pub fn logout(&self, token: &str, reason: &str) -> Result<(), ApiError> {
        let resp = self
            .player_request(reqwest::Method::POST, "player/logout", token)?
            .json(&serde_json::json!({ "reason": reason }))
            .send()
            .map_err(network)?;
        check(resp).map(|_| ())
    }

    /// `POST /game-token`: the game API token for a launch of `game`
    /// (1-based `option`), for the signed-in player when `player_token` is
    /// given. `Ok(None)`: the platform doesn't deploy that package here
    /// (`404 not_a_platform_game`). Short timeout: a launch waits for it.
    pub fn game_token(
        &self,
        player_token: Option<&str>,
        game: &str,
        option: usize,
    ) -> Result<Option<super::game_api::GameToken>, ApiError> {
        let mut req = self
            .http
            .post(self.url("game-token"))
            .bearer_auth(&self.token)
            .timeout(GAME_TOKEN_TIMEOUT)
            .json(&serde_json::json!({ "gameId": game, "launchOption": option }));
        if let Some(t) = player_token {
            req = req.header(PLAYER_TOKEN_HEADER, player_header(t)?);
        }
        let resp = req.send().map_err(network)?;
        if resp.status().as_u16() == 404 {
            let mut body = String::new();
            let _ = resp.take(4096).read_to_string(&mut body);
            return match error_code(&body).0.as_deref() {
                Some("not_a_platform_game") => Ok(None),
                _ => Err(ApiError::Status(404, String::new())),
            };
        }
        read_json(check(resp)?).map(Some)
    }

    /// `GET /leaderboards/{id}`: the top entries of one period (the
    /// leaderboard's first enabled one when `period` is `None`).
    pub fn leaderboard(
        &self,
        player_token: Option<&str>,
        id: &str,
        period: Option<&str>,
        limit: u32,
    ) -> Result<serde_json::Value, ApiError> {
        let mut path = format!("leaderboards/{}?limit={limit}", path_segment(id));
        if let Some(p) = period {
            path.push_str(&format!("&period={}", path_segment(p)));
        }
        let mut req = self
            .http
            .get(self.url(&path))
            .bearer_auth(&self.token)
            .timeout(LEADERBOARD_TIMEOUT);
        if let Some(t) = player_token {
            req = req.header(PLAYER_TOKEN_HEADER, player_header(t)?);
        }
        read_json(check(req.send().map_err(network)?)?)
    }

    /// Adds or removes a favourite; returns the full list.
    pub fn set_favorite(&self, token: &str, game: &str, on: bool) -> Result<Vec<String>, ApiError> {
        #[derive(serde::Deserialize)]
        struct Favorites {
            favorites: Vec<String>,
        }
        let method = if on {
            reqwest::Method::PUT
        } else {
            reqwest::Method::DELETE
        };
        let path = format!("player/favorites/{}", path_segment(game));
        let resp = self
            .player_request(method, &path, token)?
            .send()
            .map_err(network)?;
        Ok(read_json::<Favorites>(check(resp)?)?.favorites)
    }

    /// Downloads one file of the player's saves into `dest` (truncated
    /// first), until `until`. The caller verifies the hash.
    pub fn fetch_player_blob(
        &self,
        token: &str,
        sha256: &str,
        dest: &Path,
        until: Instant,
    ) -> Result<(), ApiError> {
        let req = self.player_request(
            reqwest::Method::GET,
            &format!("player/blobs/{sha256}"),
            token,
        )?;
        download_save_file(req, sha256, dest, until)
    }

    /// `GET /common-saves/{slug}?preset=…`: the current common save of one
    /// preset of the game, for a launch ([`LaunchLimits::answer`]).
    pub fn common_save(&self, game: &str, preset: &str) -> Result<CommonSave, ApiError> {
        let query: String = url::form_urlencoded::byte_serialize(preset.as_bytes()).collect();
        let resp = self
            .http
            .get(self.url(&format!(
                "common-saves/{}?preset={query}",
                path_segment(game)
            )))
            .bearer_auth(&self.token)
            .timeout(self.launch.answer)
            .send()
            .map_err(network)?;
        read_json(check(resp)?)
    }

    /// Downloads one file of the game's common saves into `dest`, until
    /// `until`; the caller verifies the hash.
    pub fn fetch_common_blob(
        &self,
        game: &str,
        sha256: &str,
        dest: &Path,
        until: Instant,
    ) -> Result<(), ApiError> {
        let req = self
            .http
            .get(self.url(&format!(
                "common-saves/{}/blobs/{sha256}",
                path_segment(game)
            )))
            .bearer_auth(&self.token);
        download_save_file(req, sha256, dest, until)
    }

    /// `PUT /common-saves/{slug}`; returns the new version.
    pub fn put_common_save(&self, game: &str, save: &CommonSaveUpload) -> Result<u64, ApiError> {
        let resp = self
            .http
            .put(self.url(&format!("common-saves/{}", path_segment(game))))
            .bearer_auth(&self.token)
            .json(save)
            .send()
            .map_err(network)?;
        Ok(read_json::<Version>(check(resp)?)?.version)
    }

    /// `HEAD /uploads/{sha256}`: whether the platform already has the file.
    pub fn has_upload(&self, sha256: &str) -> Result<bool, ApiError> {
        let resp = self
            .http
            .head(self.url(&format!("uploads/{sha256}")))
            .bearer_auth(&self.token)
            .send()
            .map_err(network)?;
        match resp.status().as_u16() {
            200 | 204 => Ok(true),
            404 => Ok(false),
            _ => Err(error_status(resp)),
        }
    }

    pub fn put_upload(&self, sha256: &str, path: &Path) -> Result<(), ApiError> {
        let io = |e: std::io::Error| ApiError::Protocol(format!("{}: {e}", path.display()));
        let file = std::fs::File::open(path).map_err(io)?;
        let size = file.metadata().map_err(io)?.len();
        let resp = self
            .http
            .put(self.url(&format!("uploads/{sha256}")))
            .bearer_auth(&self.token)
            .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
            .timeout(TRANSFER_TIMEOUT)
            .body(reqwest::blocking::Body::sized(file, size))
            .send()
            .map_err(network)?;
        check(resp).map(|_| ())
    }

    /// `PUT /uploads/{sha256}` of bytes already in memory.
    pub fn put_upload_bytes(&self, sha256: &str, data: Vec<u8>) -> Result<(), ApiError> {
        let resp = self
            .http
            .put(self.url(&format!("uploads/{sha256}")))
            .bearer_auth(&self.token)
            .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
            .timeout(TRANSFER_TIMEOUT)
            .body(data)
            .send()
            .map_err(network)?;
        check(resp).map(|_| ())
    }

    /// `POST /logs`: the launcher's log files, uploaded before.
    pub fn post_logs(&self, report: &super::logs::LogsReport) -> Result<(), ApiError> {
        self.post("logs", report).map(|_| ())
    }

    pub fn post_screenshot(&self, shot: &ScreenshotUpload) -> Result<(), ApiError> {
        self.post("screenshots", shot).map(|_| ())
    }

    pub fn post_player_event(&self, event: &PlayerEventUpload) -> Result<(), ApiError> {
        self.post("player-events", event).map(|_| ())
    }

    /// `POST /forgotten-players`: those of `players` whose data was deleted
    /// on the platform. Empty with a platform that predates it (`404`).
    pub fn forgotten_players(&self, players: &[String]) -> Result<Vec<String>, ApiError> {
        #[derive(Serialize)]
        struct Body<'a> {
            players: &'a [String],
        }
        match self.post("forgotten-players", &Body { players }) {
            Ok(resp) => Ok(read_json::<Forgotten>(resp)?.forgotten),
            Err(ApiError::Status(404, _)) => Ok(Vec::new()),
            Err(e) => Err(e),
        }
    }

    /// `PUT /saves/{slug}`; returns the new version.
    pub fn put_save(&self, game: &str, save: &SaveUpload) -> Result<u64, ApiError> {
        let resp = self
            .http
            .put(self.url(&format!("saves/{}", path_segment(game))))
            .bearer_auth(&self.token)
            .json(save)
            .send()
            .map_err(network)?;
        Ok(read_json::<Version>(check(resp)?)?.version)
    }

    /// The config the platform keeps for this station. `None` when it keeps
    /// none (`204`), or predates the feature (`404`).
    pub fn station_config(&self) -> Result<Option<super::station_config::ManagedConfig>, ApiError> {
        let resp = self
            .http
            .get(self.url("config"))
            .bearer_auth(&self.token)
            .send()
            .map_err(network)?;
        match resp.status().as_u16() {
            204 | 404 => Ok(None),
            200 => read_json(resp).map(Some),
            _ => Err(error_status(resp)),
        }
    }

    pub fn post_status<T: Serialize>(&self, status: &T) -> Result<(), ApiError> {
        self.post("status", status).map(|_| ())
    }

    pub fn post_metrics(&self, report: &super::metrics::MetricsReport) -> Result<(), ApiError> {
        self.post("metrics", report).map(|_| ())
    }

    /// `POST /usage`: the sums of the usage counters, hour by hour.
    pub fn post_usage(&self, counters: &[super::usage::UsageEntry]) -> Result<(), ApiError> {
        #[derive(Serialize)]
        struct Body<'a> {
            counters: &'a [super::usage::UsageEntry],
        }
        self.post("usage", &Body { counters }).map(|_| ())
    }

    pub fn post_incidents(
        &self,
        incidents: &[super::incidents::IncidentRecord],
    ) -> Result<(), ApiError> {
        #[derive(Serialize)]
        struct Body<'a> {
            incidents: &'a [super::incidents::IncidentRecord],
        }
        self.post("incidents", &Body { incidents }).map(|_| ())
    }

    /// Uploads a batch; returns the server's `accepted` count.
    pub fn post_sessions(&self, sessions: &[SessionRecord]) -> Result<u64, ApiError> {
        #[derive(Serialize)]
        struct Body<'a> {
            sessions: &'a [SessionRecord],
        }
        let resp = self.post("sessions", &Body { sessions })?;
        Ok(read_json::<SessionsAccepted>(resp)?.accepted)
    }
}

impl SyncSource for StationClient {
    fn deployment(&self, if_none_match: Option<&str>) -> Result<Option<Deployment>, ApiError> {
        let mut req = self
            .http
            .get(self.url("deployment"))
            .bearer_auth(&self.token);
        if let Some(rev) = if_none_match {
            req = req.header(reqwest::header::IF_NONE_MATCH, format!("\"{rev}\""));
        }
        let resp = req.send().map_err(network)?;
        match resp.status().as_u16() {
            304 => Ok(None),
            200 => read_json(resp).map(Some),
            _ => Err(error_status(resp)),
        }
    }

    fn fetch_blob(
        &self,
        sha256: &str,
        part: &Path,
        size: u64,
        progress: &mut dyn FnMut(u64),
    ) -> Result<(), ApiError> {
        let io = |e: std::io::Error| ApiError::Network(format!("{}: {e}", part.display()));
        let mut retried_416 = false;
        loop {
            let have = match std::fs::metadata(part) {
                Ok(m) if m.len() <= size => m.len(),
                Ok(_) => {
                    std::fs::remove_file(part).map_err(io)?;
                    0
                }
                Err(_) => 0,
            };
            progress(have);
            if have == size {
                if size == 0 {
                    std::fs::File::create(part).map_err(io)?;
                }
                return Ok(());
            }

            let mut req = self
                .http
                .get(self.url(&format!("blobs/{sha256}")))
                .bearer_auth(&self.token);
            if have > 0 {
                req = req.header(reqwest::header::RANGE, format!("bytes={have}-"));
            }
            let resp = req.send().map_err(network)?;
            let (mut file, mut written) = match resp.status().as_u16() {
                206 if have > 0 => {
                    let range_ok = resp
                        .headers()
                        .get(reqwest::header::CONTENT_RANGE)
                        .and_then(|v| v.to_str().ok())
                        .is_some_and(|v| v.starts_with(&format!("bytes {have}-")));
                    if !range_ok {
                        return Err(ApiError::Protocol(
                            "206 response with a mismatching Content-Range".into(),
                        ));
                    }
                    let f = std::fs::OpenOptions::new()
                        .append(true)
                        .open(part)
                        .map_err(io)?;
                    (f, have)
                }
                200 => (std::fs::File::create(part).map_err(io)?, 0),
                416 if !retried_416 => {
                    // Our part file doesn't fit the blob - start over once.
                    retried_416 = true;
                    std::fs::remove_file(part).map_err(io)?;
                    continue;
                }
                _ => return Err(error_status(resp)),
            };
            progress(written);

            let mut body = resp;
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                let n = body
                    .read(&mut buf)
                    .map_err(|e| ApiError::Network(e.to_string()))?;
                if n == 0 {
                    break;
                }
                if written + n as u64 > size {
                    drop(file);
                    let _ = std::fs::remove_file(part);
                    return Err(ApiError::Protocol(format!(
                        "blob {sha256} is larger than the {size} bytes announced"
                    )));
                }
                file.write_all(&buf[..n]).map_err(io)?;
                written += n as u64;
                progress(written);
            }
            file.sync_all().map_err(io)?;
            if written != size {
                return Err(ApiError::Network(format!(
                    "blob {sha256}: connection closed after {written} of {size} bytes"
                )));
            }
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_base_appends_the_protocol_path() {
        assert_eq!(
            api_base("https://launcher.example.com").unwrap(),
            "https://launcher.example.com/api/station/v1"
        );
        assert_eq!(
            api_base("https://example.com/sub/").unwrap(),
            "https://example.com/sub/api/station/v1"
        );
        assert_eq!(
            api_base(" http://127.0.0.1:8080 ").unwrap(),
            "http://127.0.0.1:8080/api/station/v1"
        );
    }

    #[test]
    fn api_base_rejects_unusable_urls() {
        for bad in [
            "",
            "launcher.example.com",
            "ftp://example.com",
            "file:///etc",
            "https://example.com/?a=1",
            "https://example.com/#x",
        ] {
            assert!(api_base(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn error_codes_come_from_the_h3_data_field() {
        assert_eq!(
            error_code(
                r#"{"statusCode":401,"data":{"code":"player_session_ended","reason":"replaced"}}"#
            ),
            (Some("player_session_ended".into()), Some("replaced".into()))
        );
        assert_eq!(error_code("not json"), (None, None));
        assert_eq!(error_code(r#"{"statusCode":401}"#), (None, None));
    }

    #[test]
    fn path_segments_are_percent_encoded() {
        assert_eq!(path_segment("celeste-2_v1.0"), "celeste-2_v1.0");
        assert_eq!(path_segment("a b/c"), "a%20b%2Fc");
    }

    #[test]
    fn api_error_messages_are_readable() {
        assert_eq!(
            ApiError::Unauthorized.to_string(),
            "station token rejected (401)"
        );
        assert_eq!(ApiError::Status(500, String::new()).to_string(), "HTTP 500");
        assert_eq!(
            ApiError::Status(404, "not found".into()).to_string(),
            "HTTP 404: not found"
        );
    }

    #[test]
    fn common_saves_parse_the_protocol_example() {
        let saved: CommonSave = serde_json::from_str(
            r#"{"preset":"save-presets/chapter-3","version":7,"updatedAt":"2026-11-02T21:14:00.000Z",
            "files":[{"name":"Saves/slot1.sav","sha256":"aa","size":4096}]}"#,
        )
        .unwrap();
        assert_eq!(saved.version, 7);
        assert_eq!(saved.files.unwrap()[0].name, "Saves/slot1.sav");
        let fresh: CommonSave = serde_json::from_str(
            r#"{"preset":"save-presets/chapter-3","version":0,"updatedAt":null,"files":null}"#,
        )
        .unwrap();
        assert_eq!((fresh.version, fresh.files), (0, None));
    }
}
