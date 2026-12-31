// SPDX-License-Identifier: GPL-3.0-or-later
//! Player sign-in, favourites, cloud memory cards and their uploads against
//! a mock web platform (the `Players` section of the station protocol).

use sha2::{Digest, Sha256};
use sidequest_launcher_lib::config::{PlayerConfig, RemoteConfig, RunnersConfig};
use sidequest_launcher_lib::memory_cards::{Emulator, MemoryCards};
use sidequest_launcher_lib::remote::client::{LaunchLimits, StationClient};
use sidequest_launcher_lib::remote::model::RemotePaths;
use sidequest_launcher_lib::remote::player::{PlayerEvent, Players};
use sidequest_launcher_lib::remote::saves::{FileSource, FileTarget, SaveKind, Saves};
use sidequest_launcher_lib::remote::uploads::Uploads;
use sidequest_launcher_lib::remote::{apply, boot};
use sidequest_launcher_lib::save_files::OffLimits;
use sidequest_launcher_lib::{Launcher, LauncherError};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tempfile::TempDir;

const TOKEN: &str = "sls_integration";
const PLAYER_TOKEN: &str = "sps_player";
const ADA: &str = "0b9c1f4e-6d0a-4c38-9a57-1f2e3d4c5b6a";
const GRACE: &str = "7f1e2d3c-4b5a-4968-8776-5a4b3c2d1e0f";

fn sha(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[derive(Default)]
struct Platform {
    polls: u32,
    ended: bool,
    /// `GET /player` that were answered with the player's state.
    player_requests: u32,
    /// `GET /player` answers 503 (the platform is unreachable for it).
    player_down: bool,
    /// Answers to this route (or, with a `/` at its end, those below it) begin
    /// and never end.
    stalls: Option<&'static str>,
    favorites: Vec<String>,
    /// `PUT /player/favorites` is answered once this is off again.
    favorites_wait: bool,
    favorites_waiting: bool,
    /// Grace signs in instead of Ada, who all the rest here belongs to.
    grace: bool,
    /// The player's slot 1 of `ico`: (version, card content).
    save: Option<(u64, Vec<u8>)>,
    /// The player's save files of `neon`: (version, path → content).
    files: Option<(u64, Vec<(String, String)>)>,
    uploads: HashMap<String, Vec<u8>>,
    /// `PUT /saves` answers this (status, body) instead of storing.
    saves_fail: Option<(&'static str, &'static str)>,
    refused: u32,
    /// `PUT /saves` is answered once this is off again.
    saves_wait: bool,
    saves_put: Vec<serde_json::Value>,
    logouts: Vec<String>,
    blob_requests: u32,
    events: Vec<serde_json::Value>,
    /// `POST /player-events` answers this (status, body) instead of storing.
    events_fail: Option<(&'static str, &'static str)>,
    events_refused: u32,
    /// Players whose data was deleted, and who the station asked about.
    forgotten: Vec<&'static str>,
    asked: Vec<Vec<String>>,
}

fn read_request(
    stream: &mut TcpStream,
) -> Option<(String, String, HashMap<String, String>, Vec<u8>)> {
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();
    let mut headers = HashMap::new();
    loop {
        let mut h = String::new();
        reader.read_line(&mut h).ok()?;
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    let len: usize = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body).ok()?;
    Some((method, path, headers, body))
}

fn respond(stream: &mut TcpStream, status: &str, body: &[u8]) {
    let head = format!(
        "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
}

/// Who signs in: session, player id and name.
fn signed_in(p: &Platform) -> String {
    let (session, id, name) = match p.grace {
        true => ("S2", GRACE, "Grace"),
        false => ("S1", ADA, "Ada"),
    };
    format!(r#""sessionId":"{session}","player":{{"id":"{id}","name":"{name}","image":null}}"#)
}

fn player_state(p: &Platform) -> String {
    if p.grace {
        return format!(r#"{{{},"favorites":[],"saves":[]}}"#, signed_in(p));
    }
    let mut saves = match &p.save {
        Some((version, data)) => format!(
            r#"{{"game":"ico","slot":1,"emulator":"pcsx2","version":{version},"updatedAt":"t","files":[{{"name":"Mcd001.ps2","sha256":"{}","size":{}}}]}}"#,
            sha(data),
            data.len()
        ),
        None => String::new(),
    };
    if let Some((version, files)) = &p.files {
        let files: Vec<_> = files
            .iter()
            .map(|(name, data)| {
                serde_json::json!({ "name": name, "sha256": sha(data.as_bytes()), "size": data.len() })
            })
            .collect();
        let save = serde_json::json!({
            "game": "neon", "slot": 1, "emulator": "files", "version": version, "files": files,
        });
        saves = [saves, save.to_string()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(",");
    }
    format!(
        r#"{{{},"favorites":{},"saves":[{saves}]}}"#,
        signed_in(p),
        serde_json::to_string(&p.favorites).unwrap()
    )
}

fn handle(stream: &mut TcpStream, st: &Arc<Mutex<Platform>>) {
    let Some((method, path, headers, body)) = read_request(stream) else {
        return;
    };
    let mut p = st.lock().unwrap();
    if headers.get("authorization").map(String::as_str) != Some(&format!("Bearer {TOKEN}")) {
        return respond(stream, "401 Unauthorized", b"{}");
    }
    let route = path.trim_start_matches("/api/station/v1/").to_string();
    let of_player = route == "player" || route.starts_with("player/");
    if of_player && !route.starts_with("player/logins") {
        let ok = headers.get("x-player-token").map(String::as_str) == Some(PLAYER_TOKEN);
        if !ok || p.ended {
            return respond(
                stream,
                "401 Unauthorized",
                br#"{"statusCode":401,"data":{"code":"player_session_ended","reason":"replaced"}}"#,
            );
        }
    }
    if p.stalls
        .is_some_and(|r| route == r || (r.ends_with('/') && route.starts_with(r)))
    {
        drop(p);
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\n{");
        return std::thread::sleep(Duration::from_secs(40));
    }
    if p.favorites_wait && route.starts_with("player/favorites/") {
        p.favorites_waiting = true;
        while p.favorites_wait {
            drop(p);
            std::thread::sleep(Duration::from_millis(10));
            p = st.lock().unwrap();
        }
    }
    while p.saves_wait && method == "PUT" && route.starts_with("saves/") {
        drop(p);
        std::thread::sleep(Duration::from_millis(10));
        p = st.lock().unwrap();
    }
    match (method.as_str(), route.as_str()) {
        ("POST", "player/logins") => {
            p.polls = 0;
            respond(
                stream,
                "201 Created",
                br#"{"id":"L1","code":"K7QM-3XWP","url":"https://web/link?code=K7QM3XWP","expiresAt":"t","pollIntervalSecs":1}"#,
            )
        }
        ("GET", "player/logins/L1") => {
            p.polls += 1;
            if p.polls == 1 {
                respond(stream, "200 OK", br#"{"status":"pending"}"#)
            } else {
                respond(
                    stream,
                    "200 OK",
                    format!(
                        r#"{{"status":"approved","token":"{PLAYER_TOKEN}",{}}}"#,
                        signed_in(&p)
                    )
                    .as_bytes(),
                )
            }
        }
        ("GET", "player") if p.player_down => respond(stream, "503 Service Unavailable", b"{}"),
        ("GET", "player") => {
            p.player_requests += 1;
            respond(stream, "200 OK", player_state(&p).as_bytes())
        }
        ("POST", "player/logout") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
            p.logouts.push(v["reason"].as_str().unwrap().to_string());
            respond(stream, "200 OK", br#"{"ok":true}"#)
        }
        ("POST", "player-events") => {
            if let Some((status, body)) = p.events_fail {
                p.events_refused += 1;
                return respond(stream, status, body.as_bytes());
            }
            p.events.push(serde_json::from_slice(&body).unwrap());
            respond(stream, "200 OK", br#"{"ok":true}"#)
        }
        ("POST", "forgotten-players") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
            let players = v["players"].as_array().unwrap().iter();
            p.asked
                .push(players.map(|id| id.as_str().unwrap().to_string()).collect());
            let body = serde_json::json!({ "forgotten": p.forgotten });
            respond(stream, "200 OK", body.to_string().as_bytes())
        }
        ("PUT", r) if r.starts_with("player/favorites/") => {
            let game = r["player/favorites/".len()..].to_string();
            p.favorites.retain(|g| g != &game);
            p.favorites.insert(0, game);
            let body = format!(
                r#"{{"favorites":{}}}"#,
                serde_json::to_string(&p.favorites).unwrap()
            );
            respond(stream, "200 OK", body.as_bytes())
        }
        ("GET", r) if r.starts_with("player/blobs/") => {
            let hash = &r["player/blobs/".len()..];
            p.blob_requests += 1;
            let file = p
                .files
                .iter()
                .flat_map(|(_, files)| files)
                .find_map(|(_, data)| {
                    (sha(data.as_bytes()) == hash).then(|| data.as_bytes().to_vec())
                });
            if let Some(data) = file {
                return respond(stream, "200 OK", &data);
            }
            match p.save.clone() {
                Some((_, data)) if sha(&data) == hash => respond(stream, "200 OK", &data),
                _ => respond(stream, "404 Not Found", b"{}"),
            }
        }
        ("HEAD", r) if r.starts_with("uploads/") => {
            let found = p.uploads.contains_key(&r["uploads/".len()..]);
            respond(stream, if found { "200 OK" } else { "404 Not Found" }, b"")
        }
        ("PUT", r) if r.starts_with("uploads/") => {
            let hash = r["uploads/".len()..].to_string();
            assert_eq!(sha(&body), hash, "uploaded content matches its hash");
            p.uploads.insert(hash, body);
            respond(stream, "201 Created", b"{}")
        }
        ("PUT", "saves/ico" | "saves/neon") => {
            if let Some((status, body)) = p.saves_fail {
                p.refused += 1;
                return respond(stream, status, body.as_bytes());
            }
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
            let version = v["baseVersion"].as_u64().unwrap_or(0) + 1;
            if v["archive"] != true {
                let files = v["files"].as_array().unwrap().iter().map(|f| {
                    let data = p.uploads[f["sha256"].as_str().unwrap()].clone();
                    (f["name"].as_str().unwrap().to_string(), data)
                });
                if route == "saves/ico" {
                    p.save = files.map(|(_, data)| (version, data)).next();
                } else {
                    let files = files
                        .map(|(name, data)| (name, String::from_utf8(data).unwrap()))
                        .collect();
                    p.files = Some((version, files));
                }
            }
            p.saves_put.push(v);
            let body = format!(r#"{{"version":{version}}}"#);
            respond(stream, "200 OK", body.as_bytes())
        }
        _ => respond(stream, "404 Not Found", b"{}"),
    }
}

fn start_platform(platform: Platform) -> (String, Arc<Mutex<Platform>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let state = Arc::new(Mutex::new(platform));
    let st = Arc::clone(&state);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let st = Arc::clone(&st);
            std::thread::spawn(move || {
                let mut stream = stream;
                handle(&mut stream, &st);
            });
        }
    });
    (url, state)
}

fn wait_for(what: &str, mut cond: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !cond() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

struct Station {
    _dir: TempDir,
    appdata: std::path::PathBuf,
    ini: std::path::PathBuf,
    cards: Arc<MemoryCards>,
    players: Arc<Players>,
    events: Arc<Mutex<Vec<PlayerEvent>>>,
}

fn station(url: &str) -> Station {
    station_after(url, |_, _| {})
}

/// A station started on what `before` left in its appdata folder (given the
/// folder and the memory cards); its PCSX2 starts on `memcards`.
fn station_after(url: &str, before: impl FnOnce(&Path, &MemoryCards)) -> Station {
    station_with(url, LaunchLimits::default(), before)
}

fn station_with(
    url: &str,
    limits: LaunchLimits,
    before: impl FnOnce(&Path, &MemoryCards),
) -> Station {
    let dir = TempDir::new().unwrap();
    let appdata = dir.path().join("appdata");
    let ini = dir.path().join("PCSX2.ini");
    std::fs::write(&ini, "[Folders]\nBios = bios\nMemoryCards = memcards\n").unwrap();
    let cfg = RemoteConfig {
        enabled: true,
        url: url.into(),
        token: TOKEN.into(),
        player: PlayerConfig {
            enabled: true,
            ..PlayerConfig::default()
        },
        ..RemoteConfig::default()
    };
    let mut runners = RunnersConfig::default();
    runners.pcsx2.settings_ini = ini.to_string_lossy().into_owned();
    let cards = MemoryCards::new(&appdata, &runners);
    before(&appdata, &cards);
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&events);
    let mut client = StationClient::new(&cfg).unwrap();
    client.launch = limits;
    let players = Players::new(
        cfg.player.clone(),
        RemotePaths::new(&appdata, &appdata.join("games")),
        client,
        Arc::clone(&cards),
        HashMap::from([
            ("ico".to_string(), SaveKind::Cards(Emulator::Pcsx2)),
            ("neon".to_string(), SaveKind::Files),
        ]),
        Box::new(move |e: &PlayerEvent| sink.lock().unwrap().push(e.clone())),
    );
    players.start();
    Station {
        _dir: dir,
        appdata,
        ini,
        cards,
        players,
        events,
    }
}

fn player_dir(appdata: &Path, player: &str) -> std::path::PathBuf {
    appdata.join("remote/players").join(player)
}

fn slot_dir(appdata: &Path, slot: u8) -> std::path::PathBuf {
    player_dir(appdata, ADA).join(format!("saves/ico/{slot}"))
}

fn sign_in(s: &Station) {
    let login = s.players.login_start().unwrap();
    assert_eq!(login.code, "K7QM-3XWP");
    assert_eq!(s.players.login_poll(&login.id).unwrap(), "pending");
    assert_eq!(s.players.login_poll(&login.id).unwrap(), "approved");
    assert!(s.players.signed_in());
}

#[test]
fn qr_sign_in_loads_the_card_and_uploads_the_played_one() {
    let (url, platform) = start_platform(Platform {
        favorites: vec!["celeste".into()],
        save: Some((3, b"cloud card v3".to_vec())),
        ..Platform::default()
    });
    let s = station(&url);
    assert!(!s.players.signed_in());
    sign_in(&s);
    assert_eq!(s.players.session_id().as_deref(), Some("S1"));

    let stored = s.appdata.join("remote/player.json");
    let mode = std::fs::metadata(&stored).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600, "the player token is private");

    // The heartbeat after sign-in brings the favourites, but no cards yet.
    let card = slot_dir(&s.appdata, 1).join("Mcd001.ps2");
    wait_for("the favourites", || {
        s.players.state().favorites == ["celeste"]
    });
    let slots = s.players.state().saves;
    assert_eq!(slots.len(), 1);
    assert_eq!(
        (slots[0].game.as_str(), slots[0].updated_at.as_deref()),
        ("ico", Some("t"))
    );
    assert!(s
        .events
        .lock()
        .unwrap()
        .iter()
        .any(|e| e.player.as_ref().is_some_and(|p| p.name == "Ada")));

    // Launch on slot 1: the card is downloaded and PCSX2 pointed at that
    // slot's folder.
    assert_eq!(platform.lock().unwrap().blob_requests, 0);
    s.players.prepare_personal("ico", Emulator::Pcsx2).unwrap();
    assert_eq!(std::fs::read(&card).unwrap(), b"cloud card v3");
    let ini = std::fs::read_to_string(&s.ini).unwrap();
    assert!(
        ini.contains(&format!(
            "MemoryCards = {}",
            slot_dir(&s.appdata, 1).display()
        )),
        "{ini}"
    );

    // The game saved; it exits.
    std::fs::write(&card, b"card after playing").unwrap();
    s.players.session_ended("ico");
    s.cards.release();
    let ini = std::fs::read_to_string(&s.ini).unwrap();
    assert!(
        ini.contains("MemoryCards = memcards"),
        "guest folder restored: {ini}"
    );

    wait_for("the save upload", || {
        !platform.lock().unwrap().saves_put.is_empty()
    });
    let p = platform.lock().unwrap();
    let put = &p.saves_put[0];
    assert_eq!(put["sessionId"], "S1");
    assert_eq!(put["slot"], 1);
    assert_eq!(put["emulator"], "pcsx2");
    assert_eq!(put["baseVersion"], 3);
    assert_eq!(put["files"][0]["name"], "Mcd001.ps2");
    assert_eq!(
        p.uploads
            .get(&sha(b"card after playing"))
            .map(Vec::as_slice),
        Some(&b"card after playing"[..])
    );
    drop(p);

    // Favourites, then sign-out.
    let favs = s.players.toggle_favorite("ico").unwrap();
    assert_eq!(favs, ["ico", "celeste"]);
    s.players.sign_out("user");
    assert!(!s.players.signed_in());
    assert!(!stored.exists());
    wait_for("the logout", || {
        platform.lock().unwrap().logouts == ["user"]
    });
    assert_eq!(
        s.events.lock().unwrap().last().unwrap().reason.as_deref(),
        Some("user")
    );
    // Their cards stay for the next time.
    assert_eq!(std::fs::read(&card).unwrap(), b"card after playing");
}

/// A player's first save showed up as empty until the next heartbeat.
#[test]
fn the_save_shows_up_as_soon_as_the_game_exits() {
    // The upload takes its time; until then the platform says "no save".
    let (url, platform) = start_platform(Platform {
        saves_wait: true,
        ..Platform::default()
    });
    let s = station(&url);
    sign_in(&s);
    wait_for("the first heartbeat", || {
        platform.lock().unwrap().player_requests > 0
    });
    s.players.prepare_personal("ico", Emulator::Pcsx2).unwrap();
    assert!(!s.players.session_ended("ico"), "nothing new in it");
    assert!(s.players.state().saves.is_empty());
    s.players.prepare_personal("ico", Emulator::Pcsx2).unwrap();
    let card = write_card(&s.appdata, 1, b"first progress");
    let before = platform.lock().unwrap().player_requests;
    assert!(s.players.session_ended("ico"));
    s.cards.release();
    assert!(card.exists());
    let saved = |s: &Station| {
        let saves = s.players.state().saves;
        saves.first().map(|save| save.updated_at.clone().unwrap())
    };
    let shown = saved(&s).expect("listed at once");
    assert_eq!(
        s.events.lock().unwrap().last().unwrap().saves[0].game,
        "ico",
        "and the frontend was told"
    );
    // Asked right at the exit; its answer doesn't take the save back.
    wait_for("the check at the exit", || {
        platform.lock().unwrap().player_requests > before
    });
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(saved(&s).as_ref(), Some(&shown));

    // Once it is uploaded, the platform is asked again.
    platform.lock().unwrap().saves_wait = false;
    wait_for("the platform's own date", || {
        saved(&s).as_deref() == Some("t")
    });
}

#[test]
fn a_slot_whose_state_is_unknown_cannot_be_started() {
    let (url, platform) = start_platform(Platform {
        player_down: true,
        ..Platform::default()
    });
    let s = station(&url);
    sign_in(&s);
    let err = s
        .players
        .prepare_personal("ico", Emulator::Pcsx2)
        .unwrap_err();
    assert!(matches!(err, LauncherError::SavesUnavailable(_)), "{err}");
    assert!(
        s.players.signed_in(),
        "an outage doesn't sign the player out"
    );
    assert!(
        std::fs::read_to_string(&s.ini)
            .unwrap()
            .contains("MemoryCards = memcards"),
        "nothing mounted"
    );

    // Back online: the state is established at launch; an empty slot
    // starts on a blank folder.
    platform.lock().unwrap().player_down = false;
    s.players.prepare_personal("ico", Emulator::Pcsx2).unwrap();
    assert!(slot_dir(&s.appdata, 1).is_dir());
    s.players.launch_failed();
    s.cards.release();
    assert!(std::fs::read_to_string(&s.ini)
        .unwrap()
        .contains("MemoryCards = memcards"));
}

#[test]
fn a_session_ended_elsewhere_signs_the_player_out() {
    let (url, platform) = start_platform(Platform::default());
    let s = station(&url);
    sign_in(&s);
    platform.lock().unwrap().ended = true;
    let err = s.players.toggle_favorite("ico").unwrap_err();
    assert!(matches!(err, LauncherError::Player(_)));
    assert!(!s.players.signed_in());
    // The heartbeat thread may have noticed first and still be emitting.
    wait_for("the sign-out event", || {
        s.events
            .lock()
            .unwrap()
            .iter()
            .any(|e| e.player.is_none() && e.reason.as_deref() == Some("replaced"))
    });
    wait_for("the stored session to be removed", || {
        !s.appdata.join("remote/player.json").exists()
    });
}

#[test]
fn a_favourite_added_on_the_website_shows_up_right_away() {
    let (url, platform) = start_platform(Platform {
        favorites: vec!["celeste".into()],
        ..Platform::default()
    });
    let s = station(&url);
    assert!(!s.players.refresh_remote(None), "nobody is signed in");
    sign_in(&s);
    wait_for("the first favourites", || {
        s.players.state().favorites == ["celeste"]
    });

    platform.lock().unwrap().favorites = vec!["ico".into(), "celeste".into()];
    assert!(!s.players.refresh_remote(Some("S0")), "another session");
    assert!(s.players.refresh_remote(Some("S1")));
    // Long before the next heartbeat, and the frontend is told.
    wait_for("the new favourite", || {
        s.events
            .lock()
            .unwrap()
            .last()
            .is_some_and(|e| e.favorites == ["ico", "celeste"])
    });
}

#[test]
fn guests_have_no_personal_slots_and_shared_launches_touch_nothing() {
    let (url, _platform) = start_platform(Platform::default());
    let s = station(&url);
    let before = std::fs::read_to_string(&s.ini).unwrap();
    let err = s
        .players
        .prepare_personal("ico", Emulator::Pcsx2)
        .unwrap_err();
    assert!(matches!(err, LauncherError::SavesUnavailable(_)), "{err}");
    s.cards.mount(Emulator::Pcsx2, None).unwrap();
    s.players.session_ended("ico");
    s.cards.release();
    assert_eq!(std::fs::read_to_string(&s.ini).unwrap(), before);
    assert!(!s.appdata.join("memory-cards/emulator-guest.json").exists());
}

/// Writes `content` as the card of slot `slot` of `ico`.
fn write_card(appdata: &Path, slot: u8, content: &[u8]) -> std::path::PathBuf {
    let dir = slot_dir(appdata, slot);
    std::fs::create_dir_all(&dir).unwrap();
    let card = dir.join("Mcd001.ps2");
    std::fs::write(&card, content).unwrap();
    card
}

fn write_json(path: &Path, value: serde_json::Value) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, serde_json::to_vec(&value).unwrap()).unwrap();
}

#[test]
fn a_game_cut_off_by_a_crash_is_uploaded_at_the_next_start() {
    let (url, platform) = start_platform(Platform {
        save: Some((3, b"cloud card v3".to_vec())),
        ..Platform::default()
    });
    // What a station that lost power mid-game leaves: the slot mounted (and
    // recorded as such), the card changed, and nobody signed in any more.
    let s = station_after(&url, |appdata, cards| {
        let card = write_card(appdata, 1, b"cloud card v3");
        cards
            .mount(Emulator::Pcsx2, Some(card.parent().unwrap()))
            .unwrap();
        write_json(
            &appdata.join("remote/mounted-save.json"),
            serde_json::json!({
                "playerId": ADA, "sessionId": "S1", "game": "ico", "slot": 1,
                "emulator": "pcsx2",
                "baseline": { "Mcd001.ps2": [sha(b"cloud card v3"), 13] },
            }),
        );
        std::fs::write(card, b"progress before the power cut").unwrap();
    });

    wait_for("the save upload", || {
        !platform.lock().unwrap().saves_put.is_empty()
    });
    let p = platform.lock().unwrap();
    let put = &p.saves_put[0];
    assert_eq!(put["sessionId"], "S1");
    assert_eq!(put["slot"], 1);
    assert_eq!(
        put["files"][0]["sha256"],
        sha(b"progress before the power cut")
    );
    drop(p);
    assert!(!s.appdata.join("remote/mounted-save.json").exists());
    assert!(
        std::fs::read_to_string(&s.ini)
            .unwrap()
            .contains("MemoryCards = memcards"),
        "the emulator gets its own cards back"
    );
}

#[test]
fn a_sync_uploads_cards_the_platform_never_got_instead_of_overwriting_them() {
    let (url, platform) = start_platform(Platform {
        save: Some((3, b"cloud card v3".to_vec())),
        ..Platform::default()
    });
    // Signed in, the slot recorded at version 3 by an older launcher (no
    // file list) - but the card on disk is newer than that.
    let s = station_after(&url, |appdata, _| {
        write_json(
            &appdata.join("remote/player.json"),
            serde_json::json!({
                "token": PLAYER_TOKEN, "sessionId": "S1",
                "player": { "id": ADA, "name": "Ada", "image": null },
            }),
        );
        write_json(
            &player_dir(appdata, ADA).join("saves.json"),
            serde_json::json!({ "games": { "ico": { "1": { "version": 3 } } } }),
        );
        write_card(appdata, 1, b"played, never uploaded");
    });
    assert!(s.players.signed_in());
    s.players.prepare_personal("ico", Emulator::Pcsx2).unwrap();

    wait_for("the save upload", || {
        !platform.lock().unwrap().saves_put.is_empty()
    });
    let put = platform.lock().unwrap().saves_put[0].clone();
    assert_eq!(put["baseVersion"], 3);
    assert_eq!(put["files"][0]["sha256"], sha(b"played, never uploaded"));
    assert_eq!(
        std::fs::read(slot_dir(&s.appdata, 1).join("Mcd001.ps2")).unwrap(),
        b"played, never uploaded",
        "not downloaded over"
    );
    assert_eq!(platform.lock().unwrap().blob_requests, 0);
}

#[test]
fn a_favourite_answered_after_the_sign_out_is_not_the_next_players() {
    let (url, platform) = start_platform(Platform {
        favorites_wait: true,
        ..Platform::default()
    });
    let s = station(&url);
    sign_in(&s);
    let answer = std::thread::scope(|scope| {
        let toggle = scope.spawn(|| s.players.toggle_favorite("celeste"));
        wait_for("the request", || platform.lock().unwrap().favorites_waiting);
        s.players.sign_out("user");
        platform.lock().unwrap().grace = true;
        sign_in(&s);
        platform.lock().unwrap().favorites_wait = false;
        toggle.join().unwrap()
    });
    let none: [String; 0] = [];
    assert_eq!(s.players.state().favorites, none);
    assert_eq!(answer.unwrap(), none, "the page shows these");
    assert_eq!(platform.lock().unwrap().favorites, ["celeste"], "Ada's");
}

#[test]
fn the_player_token_never_follows_a_redirect_to_another_host() {
    let elsewhere = TcpListener::bind("127.0.0.1:0").unwrap();
    let elsewhere_url = format!("http://{}", elsewhere.local_addr().unwrap());
    let reached = Arc::new(Mutex::new(false));
    {
        let reached = Arc::clone(&reached);
        std::thread::spawn(move || {
            for mut stream in elsewhere.incoming().flatten() {
                *reached.lock().unwrap() = true;
                respond(&mut stream, "200 OK", b"{}");
            }
        });
    }
    // The platform answers every request with a redirect to another host.
    let platform = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", platform.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut stream in platform.incoming().flatten() {
            let _ = read_request(&mut stream);
            let head = format!(
                "HTTP/1.1 302 Found\r\nLocation: {elsewhere_url}/api/station/v1/player\r\n\
                 Content-Length: 0\r\nConnection: close\r\n\r\n"
            );
            let _ = stream.write_all(head.as_bytes());
        }
    });
    let cfg = RemoteConfig {
        enabled: true,
        url,
        token: TOKEN.into(),
        ..RemoteConfig::default()
    };
    let client = StationClient::new(&cfg).unwrap();
    assert!(client.player(PLAYER_TOKEN).is_err());
    std::thread::sleep(Duration::from_millis(200));
    assert!(!*reached.lock().unwrap(), "the other host got a request");
}

#[test]
fn cards_an_older_launcher_left_are_kept_in_the_history_before_a_newer_save_loads() {
    let (url, platform) = start_platform(Platform {
        save: Some((5, b"cloud card v5".to_vec())),
        ..Platform::default()
    });
    // An older launcher recorded version 3 without its files; the platform
    // is at 5 by now. Played here since 3, or just an older card? Unknown.
    let s = station_after(&url, |appdata, _| {
        write_json(
            &appdata.join("remote/player.json"),
            serde_json::json!({
                "token": PLAYER_TOKEN, "sessionId": "S1",
                "player": { "id": ADA, "name": "Ada", "image": null },
            }),
        );
        write_json(
            &player_dir(appdata, ADA).join("saves.json"),
            serde_json::json!({ "games": { "ico": { "1": { "version": 3 } } } }),
        );
        write_card(appdata, 1, b"maybe progress");
    });
    let card = slot_dir(&s.appdata, 1).join("Mcd001.ps2");
    s.players.prepare_personal("ico", Emulator::Pcsx2).unwrap();
    assert_eq!(std::fs::read(&card).unwrap(), b"cloud card v5");
    wait_for("the history upload", || {
        !platform.lock().unwrap().saves_put.is_empty()
    });
    let p = platform.lock().unwrap();
    assert_eq!(p.saves_put[0]["archive"], true);
    assert_eq!(p.saves_put[0]["files"][0]["sha256"], sha(b"maybe progress"));
    assert!(p.uploads.contains_key(&sha(b"maybe progress")));
}

// ── Save files (`saves` in the manifest) ────────────────────────────────────

/// The game's save folder on the station, with a guest's progress in it.
fn game_folder(dir: &Path) -> std::path::PathBuf {
    let root = dir.join("home/Neon");
    write_tree(
        &root,
        &[
            ("settings.ini", "station settings"),
            ("Saves/slot1.sav", "guest slot 1"),
            ("Saves/deep/world.dat", "guest world"),
        ],
    );
    root
}

fn write_tree(root: &Path, files: &[(&str, &str)]) {
    for (rel, data) in files {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, data).unwrap();
    }
}

/// What a game sees below `root`: linked files are files.
fn tree(root: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut todo = vec![root.to_path_buf()];
    while let Some(dir) = todo.pop() {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                todo.push(path);
                continue;
            }
            let rel = path.strip_prefix(root).unwrap().to_string_lossy();
            let data = std::fs::read_to_string(&path).unwrap();
            out.push((rel.into_owned(), data));
        }
    }
    out.sort();
    out
}

fn pairs(files: &[(&str, &str)]) -> Vec<(String, String)> {
    files
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

fn neon_target(appdata: &Path, root: &Path) -> FileTarget {
    FileTarget {
        root: root.to_path_buf(),
        rules: vec!["Saves/".into(), "!*.log".into()],
        off_limits: OffLimits::new(
            appdata,
            &appdata.join("games/neon"),
            &Launcher::Steam {
                app_id: 1,
                args: vec![],
            },
            &[],
        ),
    }
}

const GUEST: &[(&str, &str)] = &[
    ("Saves/deep/world.dat", "guest world"),
    ("Saves/slot1.sav", "guest slot 1"),
    ("settings.ini", "station settings"),
];

fn cloud_files() -> Platform {
    Platform {
        files: Some((
            3,
            pairs(&[
                ("Saves/slot1.sav", "ada 1"),
                ("Saves/deep/a/b.dat", "ada b"),
            ]),
        )),
        ..Platform::default()
    }
}

#[test]
fn save_files_are_exchanged_for_a_launch_and_uploaded_afterwards() {
    let (url, platform) = start_platform(cloud_files());
    let s = station(&url);
    let root = game_folder(&s.appdata.join(".."));
    // A guest has no save of their own.
    assert!(s
        .players
        .prepare_files("neon", neon_target(&s.appdata, &root), FileSource::Own)
        .is_err());
    assert_eq!(tree(&root), pairs(GUEST));

    sign_in(&s);
    s.players
        .prepare_files("neon", neon_target(&s.appdata, &root), FileSource::Own)
        .unwrap();
    assert_eq!(
        tree(&root),
        pairs(&[
            ("Saves/deep/a/b.dat", "ada b"),
            ("Saves/slot1.sav", "ada 1"),
            ("settings.ini", "station settings"),
        ])
    );

    // The game changes one save, adds one, removes one - and writes a log.
    write_tree(
        &root,
        &[
            ("Saves/slot1.sav", "ada 1, further"),
            ("Saves/slot2.sav", "ada 2"),
            ("Saves/today.log", "noise"),
        ],
    );
    std::fs::remove_file(root.join("Saves/deep/a/b.dat")).unwrap();
    s.players.session_ended("neon");

    let mut after = GUEST.to_vec();
    after.insert(2, ("Saves/today.log", "noise"));
    assert_eq!(tree(&root), pairs(&after), "the station's files are back");
    wait_for("the upload", || {
        platform.lock().unwrap().saves_put.len() == 1
    });
    let p = platform.lock().unwrap();
    let put = &p.saves_put[0];
    assert_eq!(
        (&put["emulator"], &put["slot"]),
        (&"files".into(), &1.into())
    );
    assert_eq!(put["baseVersion"], 3);
    let names: Vec<_> = put["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Saves/slot1.sav", "Saves/slot2.sav"]);
    assert_eq!(p.uploads[&sha(b"ada 1, further")], b"ada 1, further");
    assert!(!s.appdata.join("remote/guest-saves").exists());
    assert!(!s.appdata.join("remote/mounted-save.json").exists());
}

#[test]
fn a_first_save_starts_empty_and_an_unchanged_one_is_not_uploaded() {
    let (url, platform) = start_platform(Platform::default());
    let s = station(&url);
    let root = game_folder(&s.appdata.join(".."));
    sign_in(&s);
    let target = || neon_target(&s.appdata, &root);
    s.players
        .prepare_files("neon", target(), FileSource::Own)
        .unwrap();
    assert_eq!(tree(&root), pairs(&[("settings.ini", "station settings")]));
    s.players.session_ended("neon");
    assert_eq!(tree(&root), pairs(GUEST));

    // The launch itself failed.
    s.players
        .prepare_files("neon", target(), FileSource::Own)
        .unwrap();
    s.players.launch_failed();
    assert_eq!(tree(&root), pairs(GUEST));

    s.players
        .prepare_files("neon", target(), FileSource::Own)
        .unwrap();
    write_tree(&root, &[("Saves/new.sav", "first")]);
    s.players.session_ended("neon");
    wait_for("the upload", || {
        !platform.lock().unwrap().saves_put.is_empty()
    });
    let p = platform.lock().unwrap();
    assert_eq!(p.saves_put.len(), 1);
    assert_eq!(p.saves_put[0]["files"][0]["name"], "Saves/new.sav");
}

// Nobody can call "Launching…" off.
#[test]
fn a_launch_gives_up_on_a_platform_that_stopped_in_the_middle_of_an_answer() {
    let (url, platform) = start_platform(cloud_files());
    let limits = LaunchLimits {
        answer: Duration::from_secs(1),
        save: Duration::from_secs(2),
    };
    let s = station_with(&url, limits, |_, _| {});
    let root = game_folder(&s.appdata.join(".."));
    sign_in(&s);
    let launch = || {
        let asked = Instant::now();
        let target = neon_target(&s.appdata, &root);
        let ready = s.players.prepare_files("neon", target, FileSource::Own);
        let waited = asked.elapsed();
        assert!(waited < Duration::from_secs(10), "waited {waited:?}");
        ready
    };
    for route in ["player", "player/blobs/"] {
        platform.lock().unwrap().stalls = Some(route);
        assert!(launch().is_err(), "{route}");
        assert_eq!(tree(&root), pairs(GUEST));
        // Nothing there that would pass for their progress.
        let copy = player_dir(&s.appdata, ADA).join("saves/neon/1");
        assert!(!copy.exists(), "{route}");
    }

    platform.lock().unwrap().stalls = None;
    launch().unwrap();
    assert_eq!(tree(&root)[1], ("Saves/slot1.sav".into(), "ada 1".into()));
    s.players.session_ended("neon");
    // The save checked during this sign-in is still good for a launch ...
    platform.lock().unwrap().stalls = Some("player");
    launch().unwrap();
    assert_eq!(tree(&root)[1], ("Saves/slot1.sav".into(), "ada 1".into()));
    s.players.session_ended("neon");
    // ... until the platform has named a newer one.
    platform.lock().unwrap().files = Some((4, pairs(&[("Saves/slot1.sav", "restored")])));
    for route in ["player/blobs/", "player"] {
        platform.lock().unwrap().stalls = Some(route);
        assert!(launch().is_err(), "{route}");
        assert_eq!(tree(&root), pairs(GUEST));
    }
}

#[test]
fn a_launch_without_knowing_the_players_save_is_refused() {
    let (url, platform) = start_platform(cloud_files());
    platform.lock().unwrap().player_down = true;
    let s = station(&url);
    let root = game_folder(&s.appdata.join(".."));
    sign_in(&s);
    assert!(s
        .players
        .prepare_files("neon", neon_target(&s.appdata, &root), FileSource::Own)
        .is_err());
    assert_eq!(tree(&root), pairs(GUEST));
}

#[test]
fn a_launch_links_the_players_files_and_only_downloads_what_is_new() {
    let (url, platform) = start_platform(cloud_files());
    let s = station(&url);
    let root = game_folder(&s.appdata.join(".."));
    let cache = player_dir(&s.appdata, ADA).join("saves/neon/1");
    let target = || neon_target(&s.appdata, &root);
    sign_in(&s);
    std::thread::sleep(Duration::from_millis(150));
    assert!(!cache.exists(), "nothing is downloaded before a launch");

    s.players
        .prepare_files("neon", target(), FileSource::Own)
        .unwrap();
    let slot1 = root.join("Saves/slot1.sav");
    assert_eq!(
        std::fs::read_link(&slot1).unwrap(),
        cache.join("Saves/slot1.sav")
    );
    assert_eq!(platform.lock().unwrap().blob_requests, 2);
    s.players.session_ended("neon");
    assert_eq!(tree(&root), pairs(GUEST));

    // Signed out and back: still there, so nothing to download - but the
    // platform is asked, and one file is newer there.
    s.players.sign_out("user");
    assert!(cache.join("Saves/slot1.sav").exists());
    sign_in(&s);
    s.players
        .prepare_files("neon", target(), FileSource::Own)
        .unwrap();
    assert_eq!(platform.lock().unwrap().blob_requests, 2);
    s.players.session_ended("neon");
    platform.lock().unwrap().files = Some((
        7,
        pairs(&[
            ("Saves/slot1.sav", "ada 1, elsewhere"),
            ("Saves/deep/a/b.dat", "ada b"),
        ]),
    ));
    s.players
        .prepare_files("neon", target(), FileSource::Own)
        .unwrap();
    assert_eq!(platform.lock().unwrap().blob_requests, 3);
    assert_eq!(std::fs::read_to_string(&slot1).unwrap(), "ada 1, elsewhere");

    // The game keeps the old file as a backup and writes a new one; another
    // backup gets a name that isn't part of the save. One file is changed
    // in place.
    std::fs::rename(&slot1, root.join("Saves/slot1.bak")).unwrap();
    std::fs::write(&slot1, "ada 1, further").unwrap();
    std::fs::write(root.join("Saves/deep/a/b.dat"), "ada b, further").unwrap();
    std::os::unix::fs::symlink(
        cache.join("Saves/slot1.sav"),
        root.join("Saves/slot1.sav.log"),
    )
    .unwrap();
    s.players.session_ended("neon");
    assert_eq!(tree(&root), pairs(GUEST), "no link stays behind");
    let saved = pairs(&[
        ("Saves/deep/a/b.dat", "ada b, further"),
        ("Saves/slot1.bak", "ada 1, elsewhere"),
        ("Saves/slot1.sav", "ada 1, further"),
    ]);
    assert_eq!(tree(&cache), saved);
    wait_for("the upload", || {
        platform.lock().unwrap().saves_put.len() == 1
    });
    let p = platform.lock().unwrap();
    assert_eq!(p.saves_put[0]["baseVersion"], 7);
    assert_eq!(p.saves_put[0]["files"].as_array().unwrap().len(), 3);
}

#[test]
fn without_the_platform_a_kept_copy_only_starts_when_checked_this_sign_in() {
    let (url, platform) = start_platform(cloud_files());
    let s = station(&url);
    let root = game_folder(&s.appdata.join(".."));
    let target = || neon_target(&s.appdata, &root);
    sign_in(&s);
    let launch = || s.players.prepare_files("neon", target(), FileSource::Own);
    launch().unwrap();
    s.players.session_ended("neon");
    platform.lock().unwrap().player_down = true;
    launch().unwrap();
    s.players.session_ended("neon");

    s.players.sign_out("user");
    sign_in(&s);
    assert!(launch().is_err(), "there may be a newer one by now");
    assert_eq!(tree(&root), pairs(GUEST));
}

#[test]
fn a_save_the_game_moved_elsewhere_is_no_way_into_the_players_copy() {
    let (url, _platform) = start_platform(cloud_files());
    let s = station(&url);
    let root = game_folder(&s.appdata.join(".."));
    sign_in(&s);
    let target = FileTarget {
        rules: vec!["Saves/*.sav".into()],
        ..neon_target(&s.appdata, &root)
    };
    s.players
        .prepare_files("neon", target, FileSource::Own)
        .unwrap();
    std::fs::create_dir(root.join("Backup")).unwrap();
    let backup = root.join("Backup/slot1.sav");
    std::fs::rename(root.join("Saves/slot1.sav"), &backup).unwrap();
    std::fs::write(root.join("Saves/slot1.sav"), "ada 2").unwrap();
    s.players.session_ended("neon");

    // A guest's game makes a backup of its own.
    std::fs::write(&backup, "guest").unwrap();
    let copy = player_dir(&s.appdata, ADA).join("saves/neon/1");
    assert_eq!(tree(&copy), pairs(&[("Saves/slot1.sav", "ada 2")]));
}

#[test]
fn progress_written_through_the_links_survives_a_crash() {
    let (url, platform) = start_platform(cloud_files());
    let mut root = std::path::PathBuf::new();
    let s = station_after(&url, |appdata, _| {
        root = appdata.parent().unwrap().join("home/Neon");
        let cache = player_dir(appdata, ADA).join("saves/neon/1");
        write_tree(&cache, &[("Saves/slot1.sav", "ada further")]);
        write_tree(
            &root,
            &[("settings.ini", "station settings"), ("Saves/new.sav", "x")],
        );
        std::os::unix::fs::symlink(cache.join("Saves/slot1.sav"), root.join("Saves/slot1.sav"))
            .unwrap();
        write_tree(&appdata.join("remote/guest-saves"), &GUEST[..2]);
        let target = neon_target(appdata, &root);
        write_json(
            &appdata.join("remote/mounted-save.json"),
            serde_json::json!({
                "playerId": ADA, "sessionId": "S1", "game": "neon", "slot": 1,
                "emulator": "files",
                "baseline": { "Saves/slot1.sav": [sha(b"ada 1"), 5] },
                "files": {
                    "root": root.canonicalize().unwrap(), "rules": target.rules,
                    "offLimits": target.off_limits, "phase": "mounted",
                },
            }),
        );
    });
    assert_eq!(tree(&root), pairs(GUEST));
    wait_for("the upload", || {
        platform.lock().unwrap().saves_put.len() == 1
    });
    let p = platform.lock().unwrap();
    assert!(p.uploads.contains_key(&sha(b"ada further")));
    assert!(p.uploads.contains_key(&sha(b"x")));
    drop(p);
    drop(s);
}

#[test]
fn a_save_too_large_to_keep_falls_back_to_the_last_complete_one() {
    let (url, platform) = start_platform(cloud_files());
    let s = station(&url);
    let root = game_folder(&s.appdata.join(".."));
    let target = || neon_target(&s.appdata, &root);
    sign_in(&s);
    s.players
        .prepare_files("neon", target(), FileSource::Own)
        .unwrap();
    std::fs::write(root.join("Saves/slot1.sav"), "half of it").unwrap();
    for i in 0..300 {
        std::fs::write(root.join(format!("Saves/{i}.sav")), "x").unwrap();
    }
    s.players.session_ended("neon");
    assert_eq!(tree(&root), pairs(GUEST));
    // Which can't be fetched now: no starting from nothing instead.
    platform.lock().unwrap().player_down = true;
    let offline = s.players.prepare_files("neon", target(), FileSource::Own);
    assert!(offline.is_err());
    assert_eq!(tree(&root), pairs(GUEST));
    platform.lock().unwrap().player_down = false;
    s.players
        .prepare_files("neon", target(), FileSource::Own)
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(root.join("Saves/slot1.sav")).unwrap(),
        "ada 1"
    );
    assert!(platform.lock().unwrap().saves_put.is_empty());
}

// The station was removed from the platform and added again meanwhile, or the
// save waited for longer than the platform takes one.
#[test]
fn progress_the_platform_refused_for_good_is_kept_and_sent_again() {
    let (url, platform) = start_platform(Platform {
        save: Some((3, b"card 3".to_vec())),
        ..cloud_files()
    });
    let s = station(&url);
    let root = game_folder(&s.appdata.join(".."));
    let slot1 = root.join("Saves/slot1.sav");
    let card = slot_dir(&s.appdata, 1).join("Mcd001.ps2");
    let launch = || {
        let target = neon_target(&s.appdata, &root);
        s.players.prepare_files("neon", target, FileSource::Own)
    };
    sign_in(&s);
    platform.lock().unwrap().saves_fail = Some((
        "409 Conflict",
        r#"{"statusCode":409,"data":{"code":"player_session_unknown"}}"#,
    ));
    launch().unwrap();
    std::fs::write(&slot1, "ada 2").unwrap();
    s.players.session_ended("neon");
    s.players.prepare_personal("ico", Emulator::Pcsx2).unwrap();
    std::fs::write(&card, "card 4").unwrap();
    s.players.session_ended("ico");
    s.cards.release();
    let queue = s.appdata.join("remote/uploads.jsonl");
    wait_for("the jobs to be dropped", || {
        platform.lock().unwrap().refused == 2 && !queue.exists()
    });

    // Meanwhile the player went on somewhere else, too. This is still only
    // here; the platform keeps the other one in the history.
    {
        let mut p = platform.lock().unwrap();
        p.saves_fail = None;
        p.files = Some((4, pairs(&[("Saves/slot1.sav", "ada, elsewhere")])));
        p.save = Some((5, b"card, elsewhere".to_vec()));
    }
    s.players.sign_out("user");
    sign_in(&s);
    launch().unwrap();
    assert_eq!(std::fs::read_to_string(&slot1).unwrap(), "ada 2");
    s.players.session_ended("neon");
    s.players.prepare_personal("ico", Emulator::Pcsx2).unwrap();
    assert_eq!(std::fs::read(&card).unwrap(), b"card 4");
    s.players.session_ended("ico");
    s.cards.release();
    wait_for("the uploads", || {
        platform.lock().unwrap().saves_put.len() == 2
    });
}

#[test]
fn an_uploaded_save_makes_way_for_a_newer_one() {
    let (url, platform) = start_platform(cloud_files());
    let s = station(&url);
    let root = game_folder(&s.appdata.join(".."));
    let slot1 = root.join("Saves/slot1.sav");
    let launch = || {
        let target = neon_target(&s.appdata, &root);
        s.players.prepare_files("neon", target, FileSource::Own)
    };
    sign_in(&s);
    launch().unwrap();
    std::fs::write(&slot1, "ada 2").unwrap();
    s.players.session_ended("neon");
    let queue = s.appdata.join("remote/uploads.jsonl");
    wait_for("the upload", || {
        platform.lock().unwrap().saves_put.len() == 1 && !queue.exists()
    });
    platform.lock().unwrap().files = Some((5, pairs(&[("Saves/slot1.sav", "ada 3, elsewhere")])));
    launch().unwrap();
    assert_eq!(std::fs::read_to_string(&slot1).unwrap(), "ada 3, elsewhere");
    s.players.session_ended("neon");
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(platform.lock().unwrap().saves_put.len(), 1);
}

#[test]
fn a_save_too_large_to_keep_leaves_the_one_before_it_in_the_queue() {
    let (url, platform) = start_platform(Platform {
        saves_fail: Some(("503 Service Unavailable", "{}")),
        ..Platform::default()
    });
    let s = station(&url);
    let root = game_folder(&s.appdata.join(".."));
    let slot1 = root.join("Saves/slot1.sav");
    let launch = |source| {
        let target = neon_target(&s.appdata, &root);
        s.players.prepare_files("neon", target, source)
    };
    let too_large = || {
        for i in 0..300 {
            std::fs::write(root.join(format!("Saves/{i}.sav")), "x").unwrap();
        }
    };
    sign_in(&s);
    launch(FileSource::Own).unwrap();
    write_tree(&root, &[("Saves/slot1.sav", "ada 1")]);
    s.players.session_ended("neon");
    wait_for("the attempt", || platform.lock().unwrap().refused > 0);

    // None of these sessions touched it.
    for source in [FileSource::New, FileSource::Own] {
        launch(source).unwrap();
        too_large();
        s.players.session_ended("neon");
    }
    launch(FileSource::Own).unwrap();
    assert_eq!(std::fs::read_to_string(&slot1).unwrap(), "ada 1");

    // This one did: only the queue has it now, so nobody starts over.
    std::fs::write(&slot1, "half of it").unwrap();
    too_large();
    s.players.session_ended("neon");
    launch(FileSource::Own).unwrap_err();
    assert_eq!(tree(&root), pairs(GUEST));
}

#[test]
fn copies_unused_for_a_month_are_deleted_unless_the_platform_never_got_them() {
    let (url, _platform) = start_platform(Platform::default());
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let days = |n: u64| now - n * 24 * 60 * 60;
    let s = station_after(&url, |appdata, _| {
        let player = |id: &str, saves: &[(&str, Option<u64>, &str)]| {
            let dir = appdata.join("remote/players").join(id);
            let mut games = serde_json::Map::new();
            for (game, used_at, on_disk) in saves {
                write_tree(&dir.join(format!("saves/{game}/1")), &[("a.sav", on_disk)]);
                let mut record =
                    serde_json::json!({ "version": 2, "files": { "a.sav": sha(b"uploaded") } });
                if let Some(t) = used_at {
                    record["usedAt"] = (*t).into();
                }
                games.insert(game.to_string(), serde_json::json!({ "1": record }));
            }
            write_json(
                &dir.join("saves.json"),
                serde_json::json!({ "games": games }),
            );
        };
        player(
            "regular",
            &[
                ("neon", Some(days(29)), "uploaded"),
                ("old", Some(days(31)), "uploaded"),
            ],
        );
        player("gone", &[("neon", Some(days(31)), "uploaded")]);
        player("unsynced", &[("neon", Some(days(90)), "progress")]);
        // Kept by a launcher that recorded no dates.
        player("undated", &[("neon", None, "uploaded")]);
    });
    let players = s.appdata.join("remote/players");
    assert!(players.join("regular/saves/neon/1/a.sav").exists());
    assert!(!players.join("regular/saves/old/1").exists());
    assert!(!players.join("gone").exists());
    assert!(players.join("unsynced/saves/neon/1/a.sav").exists());
    assert!(players.join("undated/saves/neon/1/a.sav").exists());
    let dated = std::fs::read_to_string(players.join("undated/saves.json")).unwrap();
    assert!(dated.contains("usedAt"), "{dated}");
}

#[test]
fn an_interrupted_exchange_is_taken_back_at_the_next_start() {
    // (phase on disk, what is in the save folder, what is in the stash, uploads)
    let ada: &[(&str, &str)] = &[("Saves/slot1.sav", "ada further")];
    let both: &[(&str, &str)] = &[
        ("Saves/deep/world.dat", "guest world"),
        ("Saves/slot1.sav", "guest slot 1"),
    ];
    type Case = (
        &'static str,
        Vec<(&'static str, &'static str)>,
        Vec<(&'static str, &'static str)>,
        usize,
    );
    let cases: Vec<Case> = vec![
        ("stashing", vec![both[0]], vec![both[1]], 0),
        ("filling", ada.to_vec(), both.to_vec(), 0),
        ("mounted", ada.to_vec(), both.to_vec(), 1),
        ("clearing", ada.to_vec(), both.to_vec(), 0),
        ("returning", vec![both[0]], vec![both[1]], 0),
    ];
    for (phase, live, stash, uploads) in cases {
        let (url, platform) = start_platform(cloud_files());
        let mut root = std::path::PathBuf::new();
        let s = station_after(&url, |appdata, _| {
            root = appdata.parent().unwrap().join("home/Neon");
            write_tree(&root, &[("settings.ini", "station settings")]);
            write_tree(&root, &live);
            write_tree(&appdata.join("remote/guest-saves"), &stash);
            let target = neon_target(appdata, &root);
            write_json(
                &appdata.join("remote/mounted-save.json"),
                serde_json::json!({
                    "playerId": ADA, "sessionId": "S1", "game": "neon", "slot": 1,
                    "emulator": "files", "baseline": {},
                    "files": {
                        "root": root.canonicalize().unwrap(), "rules": target.rules,
                        "offLimits": target.off_limits, "phase": phase,
                    },
                }),
            );
        });
        assert_eq!(tree(&root), pairs(GUEST), "{phase}");
        assert!(!s.appdata.join("remote/mounted-save.json").exists());
        if uploads > 0 {
            wait_for("the upload", || {
                platform.lock().unwrap().saves_put.len() == uploads
            });
        } else {
            std::thread::sleep(Duration::from_millis(150));
        }
        assert_eq!(platform.lock().unwrap().saves_put.len(), uploads, "{phase}");
    }
}

/// `neon` at `revision` as the platform deploys it: a manifest, no saves.
fn neon_package(revision: &str) -> serde_json::Value {
    serde_json::json!([{
        "id": "neon", "version": revision,
        "files": [{ "path": "manifest.yaml", "sha256": sha(revision.as_bytes()), "size": revision.len() }],
    }])
}

/// The record of player u1's game, cut off while its save was in `root`.
fn cut_off_in(appdata: &Path, root: &Path) {
    let target = neon_target(appdata, root);
    write_json(
        &appdata.join("remote/mounted-save.json"),
        serde_json::json!({
            "playerId": ADA, "sessionId": "S1", "game": "neon", "slot": 1,
            "emulator": "files",
            "baseline": { "Saves/slot1.sav": [sha(b"ada 1"), 5] },
            "files": {
                "root": root, "rules": target.rules,
                "offLimits": target.off_limits, "phase": "mounted",
            },
        }),
    );
}

// The package folder holds what the game wrote. An update that waited for the
// game to end must not replace it at the next start before that is collected.
#[test]
fn an_update_waits_until_a_game_cut_off_in_its_package_is_collected() {
    let (url, platform) = start_platform(cloud_files());
    let mut saves = std::path::PathBuf::new();
    let s = station_after(&url, |appdata, _| {
        let games = appdata.join("games");
        write_tree(&games.join("neon"), &[("manifest.yaml", "r1")]);
        write_tree(
            &games.join(".remote-staging/pkgs/neon"),
            &[("manifest.yaml", "r2")],
        );
        write_json(
            &appdata.join("remote/applied.json"),
            serde_json::json!({
                "revision": "r1", "appliedAt": "t", "categories": [],
                "games": neon_package("r1"),
            }),
        );
        write_json(
            &appdata.join("remote/staged.json"),
            serde_json::json!({
                "deployment": { "revision": "r2", "games": neon_package("r2") },
                "stagedAt": "t", "stagedPackages": ["neon"],
            }),
        );
        let root = games.join("neon/build");
        let cache = player_dir(appdata, ADA).join("saves/neon/1");
        write_tree(&cache, &[("Saves/slot1.sav", "ada 1")]);
        write_tree(&root, &[("Saves/new.sav", "ada, chapter 2")]);
        std::os::unix::fs::symlink(cache.join("Saves/slot1.sav"), root.join("Saves/slot1.sav"))
            .unwrap();
        write_tree(&appdata.join("remote/guest-saves"), &GUEST[..2]);
        saves = root.canonicalize().unwrap();
        cut_off_in(appdata, &saves);

        let cfg = RemoteConfig {
            enabled: true,
            url: url.clone(),
            token: TOKEN.into(),
            ..RemoteConfig::default()
        };
        let booted = boot(&cfg, appdata, &games).unwrap();
        assert_eq!(booted.applied().unwrap().revision, "r1");
        assert!(saves.join("Saves/new.sav").exists());
    });
    assert_eq!(tree(&saves), pairs(&GUEST[..2]), "the station's are back");
    wait_for("the upload", || {
        platform.lock().unwrap().saves_put.len() == 1
    });
    assert_eq!(
        platform.lock().unwrap().files.as_ref().unwrap().1,
        pairs(&[
            ("Saves/new.sav", "ada, chapter 2"),
            ("Saves/slot1.sav", "ada 1"),
        ])
    );

    let paths = RemotePaths::new(&s.appdata, &s.appdata.join("games"));
    assert_eq!(
        apply::apply_pending(&paths).newly_applied.as_deref(),
        Some("r2")
    );
    let manifest = s.appdata.join("games/neon/manifest.yaml");
    assert_eq!(std::fs::read_to_string(manifest).unwrap(), "r2");
}

// Older launchers replaced the package first: its save folder is gone, and
// they refused every launch from then on.
#[test]
fn a_station_whose_save_folder_is_gone_recovers_at_the_next_start() {
    for installed in [true, false] {
        let (url, platform) = start_platform(cloud_files());
        let s = station_after(&url, |appdata, _| {
            let games = appdata.join("games");
            std::fs::create_dir_all(&games).unwrap();
            if installed {
                write_tree(&games.join("neon"), &[("manifest.yaml", "r2")]);
            }
            let cache = player_dir(appdata, ADA).join("saves/neon/1");
            write_tree(&cache, &[("Saves/slot1.sav", "ada further")]);
            write_tree(&appdata.join("remote/guest-saves"), &GUEST[..2]);
            cut_off_in(appdata, &games.canonicalize().unwrap().join("neon/build"));
        });
        assert!(!s.appdata.join("remote/mounted-save.json").exists());
        s.players.saves().settle().unwrap();
        let cache = player_dir(&s.appdata, ADA).join("saves/neon/1");
        assert_eq!(tree(&cache), pairs(&[("Saves/slot1.sav", "ada further")]));

        let neon = s.appdata.join("games/neon");
        if installed {
            assert_eq!(tree(&neon.join("build")), pairs(&GUEST[..2]));
        } else {
            // A folder made for them would pass for a game installed by hand.
            assert!(!neon.exists());
            let kept = std::fs::read_dir(s.appdata.join("remote"))
                .unwrap()
                .flatten()
                .find(|e| e.file_name().to_string_lossy().starts_with("guest-saves"))
                .expect("the station's files are kept");
            assert_eq!(tree(&kept.path()), pairs(&GUEST[..2]));
        }
        std::thread::sleep(Duration::from_millis(150));
        assert!(
            platform.lock().unwrap().saves_put.is_empty(),
            "never an empty save in place of theirs"
        );

        // And the player goes on with what they had.
        let root = game_folder(&s.appdata.join(".."));
        sign_in(&s);
        s.players
            .prepare_files("neon", neon_target(&s.appdata, &root), FileSource::Own)
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(root.join("Saves/slot1.sav")).unwrap(),
            "ada further"
        );
    }
}

#[test]
fn a_game_that_deletes_its_save_folder_costs_nobody_their_save() {
    let (url, platform) = start_platform(cloud_files());
    let s = station(&url);
    let root = game_folder(&s.appdata.join(".."));
    let target = || neon_target(&s.appdata, &root);
    sign_in(&s);
    s.players
        .prepare_files("neon", target(), FileSource::Own)
        .unwrap();
    std::fs::remove_dir_all(&root).unwrap();
    s.players.session_ended("neon");
    s.players.saves().settle().unwrap();
    assert_eq!(tree(&root), pairs(&GUEST[..2]), "the station's are back");

    s.players
        .prepare_files("neon", target(), FileSource::Own)
        .unwrap();
    assert_eq!(
        tree(&root),
        pairs(&[
            ("Saves/deep/a/b.dat", "ada b"),
            ("Saves/slot1.sav", "ada 1"),
        ])
    );
    assert!(platform.lock().unwrap().saves_put.is_empty());
}

// PCSX2 has memory cards in one file and as a folder of files.
#[test]
fn a_file_and_a_folder_of_the_same_name_are_exchanged() {
    let file: &[(&str, &str)] = &[("Game.ps2", "one file")];
    let folder: &[(&str, &str)] = &[("Game.ps2/BESLES-1/save", "in a folder")];
    for (guest, ada) in [(file, folder), (folder, file)] {
        let (url, platform) = start_platform(Platform {
            files: Some((3, pairs(ada))),
            ..Platform::default()
        });
        let s = station(&url);
        let root = s.appdata.join("../memcards");
        write_tree(&root, guest);
        sign_in(&s);
        for _ in 0..2 {
            let target = FileTarget {
                rules: vec!["Game.ps2".into()],
                ..neon_target(&s.appdata, &root)
            };
            s.players
                .prepare_files("neon", target, FileSource::Own)
                .unwrap();
            assert_eq!(tree(&root), pairs(ada));
            s.players.session_ended("neon");
            assert_eq!(tree(&root), pairs(guest));
        }
        assert!(!s.appdata.join("remote/mounted-save.json").exists());
        assert!(platform.lock().unwrap().saves_put.is_empty());
    }
}

#[test]
fn a_save_folder_nobody_can_tidy_up_only_stops_its_own_game() {
    let (url, platform) = start_platform(cloud_files());
    let s = station(&url);
    let root = game_folder(&s.appdata.join(".."));
    let saves = s.players.saves();
    sign_in(&s);
    s.players
        .prepare_files("neon", neon_target(&s.appdata, &root), FileSource::Own)
        .unwrap();
    // A folder in the place of the station's file, with a file in it that is
    // no part of the save: it can't go back.
    std::fs::remove_file(root.join("Saves/slot1.sav")).unwrap();
    write_tree(
        &root,
        &[("Saves/slot1.sav/x.log", "?"), ("Saves/new.sav", "ada 2")],
    );
    s.players.session_ended("neon");
    let record = s.appdata.join("remote/mounted-save.json");
    let stash = s.appdata.join("remote/guest-saves");
    assert!(record.exists());

    // Launches that would come across those files.
    let real = root.canonicalize().unwrap();
    assert!(saves.settle_for("neon", &[]).is_err());
    for folder in [
        root.clone(),
        root.join("Saves"),
        real.parent().unwrap().into(),
    ] {
        assert!(saves
            .settle_for("neon-cup", std::slice::from_ref(&folder))
            .is_err());
    }
    // All others start.
    let elsewhere = s.appdata.join("../elsewhere");
    write_tree(&elsewhere, &[("Saves/a.sav", "guest")]);
    saves
        .settle_for("ico", &[elsewhere.clone(), real.with_file_name("Neon 2")])
        .unwrap();

    // But not on exchanged files: there is one record, and one stash.
    let (left, kept) = (std::fs::read(&record).unwrap(), tree(&stash));
    assert_eq!(kept, pairs(&GUEST[1..2]));
    assert!(s
        .players
        .prepare_files(
            "neon-2",
            neon_target(&s.appdata, &elsewhere),
            FileSource::New
        )
        .is_err());
    s.players.launch_failed();
    assert!(s.players.prepare_personal("ico", Emulator::Pcsx2).is_err());
    s.players.launch_failed();
    assert_eq!(tree(&elsewhere), pairs(&[("Saves/a.sav", "guest")]));
    assert_eq!(
        (std::fs::read(&record).unwrap(), tree(&stash)),
        (left, kept)
    );

    // Tidied up by hand.
    std::fs::remove_dir_all(root.join("Saves/slot1.sav")).unwrap();
    saves.settle_for("neon", &[]).unwrap();
    assert_eq!(tree(&root), pairs(GUEST));
    wait_for("the upload", || {
        platform.lock().unwrap().saves_put.len() == 1
    });
}

#[test]
fn a_new_game_becomes_the_players_save_and_a_preset_never_does() {
    let (url, platform) = start_platform(cloud_files());
    let s = station(&url);
    let root = game_folder(&s.appdata.join(".."));
    let preset = s.appdata.join("../preset");
    write_tree(
        &preset,
        &[("Saves/slot1.sav", "100 %"), ("readme.txt", "not a save")],
    );
    let target = || neon_target(&s.appdata, &root);
    let complete = pairs(&[
        ("Saves/slot1.sav", "100 %"),
        ("settings.ini", "station settings"),
    ]);

    // Guests: both start as promised, and leave nothing behind.
    for (source, expected) in [
        (FileSource::Preset(&preset), complete.clone()),
        (
            FileSource::New,
            pairs(&[("settings.ini", "station settings")]),
        ),
    ] {
        s.players.prepare_files("neon", target(), source).unwrap();
        assert_eq!(tree(&root), expected);
        write_tree(&root, &[("Saves/slot9.sav", "guest progress")]);
        s.players.session_ended("neon");
        assert_eq!(tree(&root), pairs(GUEST));
    }

    sign_in(&s);
    s.players
        .prepare_files("neon", target(), FileSource::Preset(&preset))
        .unwrap();
    assert_eq!(tree(&root), complete);
    write_tree(&root, &[("Saves/slot1.sav", "beyond 100 %")]);
    s.players.session_ended("neon");
    assert_eq!(tree(&root), pairs(GUEST));
    assert_eq!(
        std::fs::read_to_string(preset.join("Saves/slot1.sav")).unwrap(),
        "100 %"
    );

    // Started and left without saving: the player's save stays.
    s.players
        .prepare_files("neon", target(), FileSource::New)
        .unwrap();
    s.players.session_ended("neon");
    std::thread::sleep(Duration::from_millis(150));
    assert!(platform.lock().unwrap().saves_put.is_empty());

    s.players
        .prepare_files("neon", target(), FileSource::New)
        .unwrap();
    write_tree(&root, &[("Saves/slot1.sav", "chapter 1")]);
    s.players.session_ended("neon");
    assert_eq!(tree(&root), pairs(GUEST));
    wait_for("the upload", || {
        platform.lock().unwrap().saves_put.len() == 1
    });
    {
        let p = platform.lock().unwrap();
        assert_eq!(
            p.saves_put[0]["baseVersion"], 3,
            "on top of the earlier save"
        );
        assert_eq!(p.saves_put[0]["files"].as_array().unwrap().len(), 1);
    }
    // And is what they continue with.
    s.players
        .prepare_files("neon", target(), FileSource::Own)
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(root.join("Saves/slot1.sav")).unwrap(),
        "chapter 1"
    );
    s.players.session_ended("neon");

    // A preset the rules find nothing in would start a blank game.
    std::fs::remove_dir_all(preset.join("Saves")).unwrap();
    assert!(s
        .players
        .prepare_files("neon", target(), FileSource::Preset(&preset))
        .is_err());
    assert_eq!(tree(&root), pairs(GUEST));
}

#[test]
fn a_preset_cut_off_by_a_crash_is_taken_out_without_a_player() {
    let dir = TempDir::new().unwrap();
    let appdata = dir.path().join("appdata");
    let root = game_folder(dir.path());
    let preset = dir.path().join("preset");
    write_tree(&preset, &[("Saves/slot1.sav", "100 %")]);
    let saves = || {
        let paths = RemotePaths::new(&appdata, &appdata.join("games"));
        Saves::new(
            paths.clone(),
            false,
            Uploads::new(&paths),
            MemoryCards::new(&appdata, &RunnersConfig::default()),
            HashMap::new(),
        )
    };
    saves()
        .prepare_files(
            None,
            "neon",
            neon_target(&appdata, &root),
            FileSource::Preset(&preset),
        )
        .unwrap();
    assert_ne!(tree(&root), pairs(GUEST));
    saves().recover();
    assert_eq!(tree(&root), pairs(GUEST));
}

#[test]
fn the_easter_egg_counts_for_whoever_is_signed_in() {
    let (url, platform) = start_platform(Platform::default());
    let s = station(&url);
    let queue = s.appdata.join("remote/uploads.jsonl");
    s.players.easter_egg_found();
    assert!(!queue.exists(), "a guest's is nobody's");

    sign_in(&s);
    s.players.easter_egg_found();
    wait_for("the event", || !platform.lock().unwrap().events.is_empty());
    let event = platform.lock().unwrap().events[0].clone();
    let mut keys: Vec<_> = event.as_object().unwrap().keys().collect();
    keys.sort();
    assert_eq!(keys, ["at", "kind", "sessionId"]);
    assert_eq!(
        (&event["sessionId"], &event["kind"]),
        (&"S1".into(), &"easter_egg".into())
    );
    assert!(event["at"].as_str().unwrap().ends_with('Z'), "{event}");
    wait_for("the queue to empty", || !queue.exists());
}

#[test]
fn an_easter_egg_found_offline_is_told_later_and_only_once() {
    let (url, platform) = start_platform(Platform {
        events_fail: Some(("503 Service Unavailable", "{}")),
        ..Platform::default()
    });
    let s = station(&url);
    sign_in(&s);
    for _ in 0..3 {
        s.players.easter_egg_found();
    }
    wait_for("the attempt", || {
        platform.lock().unwrap().events_refused > 0
    });
    s.players.sign_out("user");
    let queued = std::fs::read_to_string(s.appdata.join("remote/uploads.jsonl")).unwrap();
    assert_eq!(queued.lines().count(), 1, "{queued}");

    // The station starts again, with nobody signed in.
    platform.lock().unwrap().events_fail = None;
    let again = station_after(&url, |appdata, _| {
        std::fs::create_dir_all(appdata.join("remote")).unwrap();
        std::fs::write(appdata.join("remote/uploads.jsonl"), &queued).unwrap();
    });
    wait_for("the event", || !platform.lock().unwrap().events.is_empty());
    assert_eq!(platform.lock().unwrap().events[0]["sessionId"], "S1");
    let queue = again.appdata.join("remote/uploads.jsonl");
    wait_for("the queue to empty", || !queue.exists());
}

#[test]
fn an_event_the_platform_never_takes_is_dropped() {
    for refusal in [
        // A platform that doesn't know events.
        ("404 Not Found", "{}"),
        ("400 Bad Request", "{}"),
        (
            "409 Conflict",
            r#"{"statusCode":409,"data":{"code":"player_session_unknown"}}"#,
        ),
    ] {
        let (url, platform) = start_platform(Platform {
            events_fail: Some(refusal),
            ..Platform::default()
        });
        let s = station(&url);
        sign_in(&s);
        s.players.easter_egg_found();
        let queue = s.appdata.join("remote/uploads.jsonl");
        wait_for(refusal.0, || {
            platform.lock().unwrap().events_refused == 1 && !queue.exists()
        });
    }
}

/// A station that keeps a save of Ada and of Grace the platform never got, both
/// still queued, and a folder that is no player's.
fn station_of_two(url: &str, signed_in: Option<&str>) -> Station {
    station_after(url, |appdata, _| {
        let mut queue = String::new();
        for (player, session) in [(ADA, "S1"), (GRACE, "S2")] {
            let content = format!("progress of {player}");
            let dir = player_dir(appdata, player);
            write_tree(&dir.join("saves/neon/1"), &[("a.sav", &content)]);
            write_json(
                &dir.join("saves.json"),
                serde_json::json!({ "games": { "neon": { "1": { "version": 1, "files": {} } } } }),
            );
            write_tree(
                &appdata.join("remote/upload-blobs"),
                &[(&sha(content.as_bytes()), &content)],
            );
            let job = serde_json::json!({
                "kind": "save", "playerId": player, "game": "neon",
                "save": {
                    "id": player, "sessionId": session, "slot": 1, "emulator": "files",
                    "baseVersion": 1, "savedAt": "2026-12-01T20:00:00.000Z",
                    "files": [{
                        "name": "a.sav", "sha256": sha(content.as_bytes()), "size": content.len(),
                    }],
                },
            });
            queue += &format!("{job}\n");
        }
        std::fs::write(appdata.join("remote/uploads.jsonl"), queue).unwrap();
        std::fs::create_dir_all(player_dir(appdata, "not-a-player")).unwrap();
        if let Some(player) = signed_in {
            write_json(
                &appdata.join("remote/player.json"),
                serde_json::json!({
                    "token": PLAYER_TOKEN, "sessionId": "S1",
                    "player": { "id": player, "name": "Ada", "image": null },
                }),
            );
        }
    })
}

#[test]
fn everything_of_a_player_whose_data_was_deleted_goes() {
    let (url, platform) = start_platform(Platform {
        saves_fail: Some(("413 Payload Too Large", "{}")),
        // Only who was asked about: never a folder the platform names.
        forgotten: vec![ADA, "not-a-player", "../.."],
        ..Platform::default()
    });
    let s = station_of_two(&url, None);
    // Refused, so both wait in the queue.
    wait_for("the uploads", || platform.lock().unwrap().refused >= 2);

    assert_eq!(s.players.saves().forget_deleted_players(), Ok(true));
    let mut asked = platform.lock().unwrap().asked.concat();
    asked.sort();
    assert_eq!(asked, [ADA, GRACE]);

    assert!(!player_dir(&s.appdata, ADA).exists());
    let grace = player_dir(&s.appdata, GRACE);
    assert!(grace.join("saves/neon/1/a.sav").exists());
    assert!(grace.join("saves.json").exists());
    let queue = std::fs::read_to_string(s.appdata.join("remote/uploads.jsonl")).unwrap();
    assert!(!queue.contains(ADA) && queue.contains(GRACE), "{queue}");
    let blobs = tree(&s.appdata.join("remote/upload-blobs"));
    assert_eq!(blobs.len(), 1, "{blobs:?}");
    assert!(blobs[0].1.contains(GRACE), "{blobs:?}");
}

#[test]
fn a_deleted_player_who_is_still_signed_in_is_forgotten_afterwards() {
    let (url, _platform) = start_platform(Platform {
        saves_fail: Some(("413 Payload Too Large", "{}")),
        player_down: true,
        forgotten: vec![ADA],
        ..Platform::default()
    });
    let s = station_of_two(&url, Some(ADA));
    assert!(s.players.signed_in());
    assert_eq!(s.players.saves().forget_deleted_players(), Ok(false));
    assert!(player_dir(&s.appdata, ADA)
        .join("saves/neon/1/a.sav")
        .exists());

    s.players.sign_out("user");
    assert_eq!(s.players.saves().forget_deleted_players(), Ok(true));
    assert!(!player_dir(&s.appdata, ADA).exists());
    assert!(player_dir(&s.appdata, GRACE).exists());
}

#[test]
fn a_platform_that_cant_be_asked_costs_nobody_their_saves() {
    let (url, _platform) = start_platform(Platform {
        stalls: Some("nothing"),
        ..Platform::default()
    });
    let s = station_of_two(&url, None);
    // Its answer to anything but the right token is `401`.
    let cfg = RemoteConfig {
        enabled: true,
        url,
        token: "sls_revoked".into(),
        ..RemoteConfig::default()
    };
    let paths = RemotePaths::new(&s.appdata, &s.appdata.join("games"));
    let uploads = Uploads::new(&paths);
    let saves = Saves::new(paths, true, uploads, Arc::clone(&s.cards), HashMap::new());
    saves.set_client(StationClient::new(&cfg).unwrap());
    assert!(saves.forget_deleted_players().is_err());
    assert!(player_dir(&s.appdata, ADA).exists());
    assert!(player_dir(&s.appdata, GRACE).exists());
}
