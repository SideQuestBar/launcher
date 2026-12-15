// SPDX-License-Identifier: GPL-3.0-or-later
//! Player sign-in, favourites, cloud memory cards and their uploads against
//! a mock web platform (the `Players` section of the station protocol).

use sha2::{Digest, Sha256};
use sidequest_launcher_lib::config::{PlayerConfig, RemoteConfig, RunnersConfig};
use sidequest_launcher_lib::memory_cards::{Emulator, MemoryCards};
use sidequest_launcher_lib::remote::client::StationClient;
use sidequest_launcher_lib::remote::model::RemotePaths;
use sidequest_launcher_lib::remote::player::{PlayerEvent, Players};
use sidequest_launcher_lib::LauncherError;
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
    /// `GET /player` answers 503 (the platform is unreachable for it).
    player_down: bool,
    favorites: Vec<String>,
    /// The player's slot 1 of `ico`: (version, card content).
    save: Option<(u64, Vec<u8>)>,
    uploads: HashMap<String, Vec<u8>>,
    saves_put: Vec<serde_json::Value>,
    logouts: Vec<String>,
    /// How long a card download takes.
    blob_delay: Duration,
    blob_requests: u32,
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

fn player_state(p: &Platform) -> String {
    let saves = match &p.save {
        Some((version, data)) => format!(
            r#"[{{"game":"ico","slot":1,"emulator":"pcsx2","version":{version},"updatedAt":"t","files":[{{"name":"Mcd001.ps2","sha256":"{}","size":{}}}]}}]"#,
            sha(data),
            data.len()
        ),
        None => "[]".into(),
    };
    format!(
        r#"{{"sessionId":"S1","player":{{"id":"u1","name":"Ada","image":null}},"favorites":{},"saves":{saves}}}"#,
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
    if route.starts_with("player") && !route.starts_with("player/logins") {
        let ok = headers.get("x-player-token").map(String::as_str) == Some(PLAYER_TOKEN);
        if !ok || p.ended {
            return respond(
                stream,
                "401 Unauthorized",
                br#"{"statusCode":401,"data":{"code":"player_session_ended","reason":"replaced"}}"#,
            );
        }
    }
    match (method.as_str(), route.as_str()) {
        ("POST", "player/logins") => respond(
            stream,
            "201 Created",
            br#"{"id":"L1","code":"K7QM-3XWP","url":"https://web/link?code=K7QM3XWP","expiresAt":"t","pollIntervalSecs":1}"#,
        ),
        ("GET", "player/logins/L1") => {
            p.polls += 1;
            if p.polls == 1 {
                respond(stream, "200 OK", br#"{"status":"pending"}"#)
            } else {
                respond(
                    stream,
                    "200 OK",
                    format!(
                        r#"{{"status":"approved","token":"{PLAYER_TOKEN}","sessionId":"S1","player":{{"id":"u1","name":"Ada","image":null}}}}"#
                    )
                    .as_bytes(),
                )
            }
        }
        ("GET", "player") if p.player_down => respond(stream, "503 Service Unavailable", b"{}"),
        ("GET", "player") => respond(stream, "200 OK", player_state(&p).as_bytes()),
        ("POST", "player/logout") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
            p.logouts.push(v["reason"].as_str().unwrap().to_string());
            respond(stream, "200 OK", br#"{"ok":true}"#)
        }
        ("PUT", r) if r.starts_with("player/favorites/") => {
            let game = r["player/favorites/".len()..].to_string();
            p.favorites.retain(|g| g != &game);
            p.favorites.insert(0, game);
            let body = format!(r#"{{"favorites":{}}}"#, serde_json::to_string(&p.favorites).unwrap());
            respond(stream, "200 OK", body.as_bytes())
        }
        ("GET", r) if r.starts_with("player/blobs/") => {
            let hash = &r["player/blobs/".len()..];
            p.blob_requests += 1;
            let delay = p.blob_delay;
            match p.save.clone() {
                Some((_, data)) if sha(&data) == hash => {
                    drop(p);
                    std::thread::sleep(delay);
                    respond(stream, "200 OK", &data)
                }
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
        ("PUT", "saves/ico") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
            p.saves_put.push(v);
            respond(stream, "200 OK", br#"{"version":4}"#)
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
    let players = Players::new(
        cfg.player.clone(),
        RemotePaths::new(&appdata, &appdata.join("games")),
        StationClient::new(&cfg).unwrap(),
        Arc::clone(&cards),
        HashMap::from([("ico".to_string(), Emulator::Pcsx2)]),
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

fn slot_dir(appdata: &Path, slot: u8) -> std::path::PathBuf {
    appdata.join(format!("remote/players/u1/saves/ico/{slot}"))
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

    // The heartbeat after sign-in brings the favourites and the cards.
    let card = slot_dir(&s.appdata, 1).join("Mcd001.ps2");
    wait_for("the card download", || {
        std::fs::read(&card).ok().as_deref() == Some(b"cloud card v3")
    });
    wait_for("the favourites", || {
        s.players.state().favorites == ["celeste"]
    });
    let slots = s.players.state().saves;
    assert_eq!(slots.len(), 1, "only filled slots are listed");
    assert_eq!(
        (slots[0].slot, slots[0].updated_at.as_deref()),
        (1, Some("t"))
    );
    assert!(s
        .events
        .lock()
        .unwrap()
        .iter()
        .any(|e| e.player.as_ref().is_some_and(|p| p.name == "Ada")));

    // Launch on slot 1: PCSX2 is pointed at that slot's folder.
    s.players
        .prepare_personal("ico", Emulator::Pcsx2, 1)
        .unwrap();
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
    // Nothing left to upload: the player's cards are removed.
    wait_for("the cache cleanup", || {
        !s.appdata.join("remote/players/u1").exists()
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
        .prepare_personal("ico", Emulator::Pcsx2, 1)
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
    s.players
        .prepare_personal("ico", Emulator::Pcsx2, 2)
        .unwrap();
    assert!(slot_dir(&s.appdata, 2).is_dir());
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
        .prepare_personal("ico", Emulator::Pcsx2, 1)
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
                "playerId": "u1", "sessionId": "S1", "game": "ico", "slot": 1,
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
                "player": { "id": "u1", "name": "Ada", "image": null },
            }),
        );
        write_json(
            &appdata.join("remote/players/u1/saves.json"),
            serde_json::json!({ "games": { "ico": { "1": { "version": 3 } } } }),
        );
        write_card(appdata, 1, b"played, never uploaded");
    });
    assert!(s.players.signed_in());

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
fn a_slow_card_download_holds_up_neither_launches_nor_the_slot_being_played() {
    let (url, platform) = start_platform(Platform {
        save: Some((3, b"cloud card v3".to_vec())),
        blob_delay: Duration::from_millis(1500),
        ..Platform::default()
    });
    let s = station(&url);
    sign_in(&s);
    wait_for("the background download to start", || {
        platform.lock().unwrap().blob_requests > 0
    });

    // Another slot launches right away, without waiting for the download.
    let started = Instant::now();
    s.players
        .prepare_personal("ico", Emulator::Pcsx2, 2)
        .unwrap();
    assert!(
        started.elapsed() < Duration::from_millis(1000),
        "{:?}",
        started.elapsed()
    );
    s.players.launch_failed();

    // Slot 1 launches with its own download; once the game played on it,
    // the background download finishing late must not replace the card.
    s.players
        .prepare_personal("ico", Emulator::Pcsx2, 1)
        .unwrap();
    let card = slot_dir(&s.appdata, 1).join("Mcd001.ps2");
    assert_eq!(std::fs::read(&card).unwrap(), b"cloud card v3");
    std::fs::write(&card, b"playing").unwrap();
    std::thread::sleep(Duration::from_millis(2000));
    assert_eq!(std::fs::read(&card).unwrap(), b"playing");
    s.players.session_ended("ico");
    wait_for("the save upload", || {
        !platform.lock().unwrap().saves_put.is_empty()
    });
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
                "player": { "id": "u1", "name": "Ada", "image": null },
            }),
        );
        write_json(
            &appdata.join("remote/players/u1/saves.json"),
            serde_json::json!({ "games": { "ico": { "1": { "version": 3 } } } }),
        );
        write_card(appdata, 1, b"maybe progress");
    });
    let card = slot_dir(&s.appdata, 1).join("Mcd001.ps2");
    wait_for("the newer save", || {
        std::fs::read(&card).ok().as_deref() == Some(b"cloud card v5")
    });
    wait_for("the history upload", || {
        !platform.lock().unwrap().saves_put.is_empty()
    });
    let p = platform.lock().unwrap();
    assert_eq!(p.saves_put[0]["archive"], true);
    assert_eq!(p.saves_put[0]["files"][0]["sha256"], sha(b"maybe progress"));
    assert!(p.uploads.contains_key(&sha(b"maybe progress")));
}
