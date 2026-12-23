// SPDX-License-Identifier: GPL-3.0-or-later
//! Common saves (a `preset` with `keepProgress`) against a mock web platform:
//! the "Common saves" section of the station protocol.

use sha2::{Digest, Sha256};
use sidequest_launcher_lib::config::{RemoteConfig, RunnersConfig};
use sidequest_launcher_lib::memory_cards::MemoryCards;
use sidequest_launcher_lib::remote::client::{LaunchLimits, StationClient};
use sidequest_launcher_lib::remote::model::RemotePaths;
use sidequest_launcher_lib::remote::saves::{encode_preset, FileSource, FileTarget, Saves};
use sidequest_launcher_lib::remote::uploads::Uploads;
use sidequest_launcher_lib::save_files::OffLimits;
use sidequest_launcher_lib::Launcher;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tempfile::TempDir;

const TOKEN: &str = "sls_integration";
const PRESET: &str = "presets/all";

fn sha(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[derive(Default)]
struct Platform {
    /// The common save of `neon`'s `presets/all`: version and files (`None`:
    /// the package's preset).
    version: u64,
    files: Option<Vec<(String, String)>>,
    /// `GET /common-saves` answers 503.
    down: bool,
    /// Answers to routes that begin like this begin and never end.
    stalls: Option<&'static str>,
    /// `PUT /common-saves` answers this instead of storing.
    put_fails: Option<&'static str>,
    uploads: HashMap<String, Vec<u8>>,
    gets: u32,
    puts: Vec<serde_json::Value>,
    blob_gets: u32,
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

fn handle(stream: &mut TcpStream, st: &Arc<Mutex<Platform>>) {
    let Some((method, path, headers, body)) = read_request(stream) else {
        return;
    };
    let mut p = st.lock().unwrap();
    if headers.get("authorization").map(String::as_str) != Some(&format!("Bearer {TOKEN}")) {
        return respond(stream, "401 Unauthorized", b"{}");
    }
    assert!(!headers.contains_key("x-player-token"), "nobody's save");
    let route = path.trim_start_matches("/api/station/v1/").to_string();
    if p.stalls.is_some_and(|r| route.starts_with(r)) {
        drop(p);
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\n{");
        return std::thread::sleep(Duration::from_secs(40));
    }
    match (method.as_str(), route.as_str()) {
        ("GET", "common-saves/neon?preset=presets%2Fall") => {
            p.gets += 1;
            if p.down {
                return respond(stream, "503 Service Unavailable", b"{}");
            }
            let files = p.files.as_ref().map(|files| {
                files
                    .iter()
                    .map(|(name, data)| {
                        serde_json::json!({ "name": name, "sha256": sha(data.as_bytes()), "size": data.len() })
                    })
                    .collect::<Vec<_>>()
            });
            let body = serde_json::json!({
                "preset": PRESET,
                "version": p.version,
                "updatedAt": if p.version == 0 { None } else { Some("t") },
                "files": files,
            });
            respond(stream, "200 OK", body.to_string().as_bytes())
        }
        ("GET", r) if r.starts_with("common-saves/neon/blobs/") => {
            let hash = &r["common-saves/neon/blobs/".len()..];
            p.blob_gets += 1;
            let file = p.files.iter().flatten().find_map(|(_, data)| {
                (sha(data.as_bytes()) == hash).then(|| data.as_bytes().to_vec())
            });
            match file {
                Some(data) => respond(stream, "200 OK", &data),
                None => respond(stream, "404 Not Found", b"{}"),
            }
        }
        ("HEAD", r) if r.starts_with("uploads/") => {
            let found = p.uploads.contains_key(&r["uploads/".len()..]);
            respond(stream, if found { "200 OK" } else { "404 Not Found" }, b"")
        }
        ("PUT", r) if r.starts_with("uploads/") => {
            let hash = r["uploads/".len()..].to_string();
            assert_eq!(sha(&body), hash);
            p.uploads.insert(hash, body);
            respond(stream, "201 Created", b"{}")
        }
        ("PUT", "common-saves/neon") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
            p.puts.push(v.clone());
            if let Some(status) = p.put_fails {
                return respond(stream, status, b"{}");
            }
            assert_eq!(v["preset"], PRESET);
            let files = v["files"]
                .as_array()
                .unwrap()
                .iter()
                .map(|f| {
                    let data = p.uploads[f["sha256"].as_str().unwrap()].clone();
                    (
                        f["name"].as_str().unwrap().to_string(),
                        String::from_utf8(data).unwrap(),
                    )
                })
                .collect();
            p.version += 1;
            p.files = Some(files);
            let body = format!(r#"{{"version":{}}}"#, p.version);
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

fn write_tree(root: &Path, files: &[(&str, &str)]) {
    for (rel, data) in files {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, data).unwrap();
    }
}

fn tree(root: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut todo = vec![root.to_path_buf()];
    while let Some(dir) = todo.pop() {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                todo.push(path);
                continue;
            }
            let rel = path.strip_prefix(root).unwrap().to_string_lossy();
            out.push((rel.into_owned(), std::fs::read_to_string(&path).unwrap()));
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

/// One station: its appdata, the game's save folder (with the station's own
/// guest progress in it) and the package's preset.
struct Station {
    _dir: TempDir,
    appdata: PathBuf,
    root: PathBuf,
    preset: PathBuf,
    url: Option<String>,
    limits: LaunchLimits,
}

const GUEST: &[(&str, &str)] = &[
    ("Saves/slot1.sav", "guest slot 1"),
    ("settings.ini", "station settings"),
];

impl Station {
    fn new(url: Option<&str>) -> Self {
        let dir = TempDir::new().unwrap();
        let appdata = dir.path().join("appdata");
        let root = dir.path().join("home/Neon");
        write_tree(&root, GUEST);
        let preset = appdata.join("games/neon/presets/all");
        write_tree(&preset, &[("Saves/slot1.sav", "chapter 3")]);
        Self {
            _dir: dir,
            appdata,
            root,
            preset,
            url: url.map(String::from),
            limits: LaunchLimits::default(),
        }
    }

    /// The launcher starting: with an upload queue when remote management is on.
    fn start(&self) -> Arc<Saves> {
        let paths = RemotePaths::new(&self.appdata, &self.appdata.join("games"));
        let uploads = Uploads::new(&paths);
        let saves = Saves::new(
            paths,
            false,
            Arc::clone(&uploads),
            MemoryCards::new(&self.appdata, &RunnersConfig::default()),
            HashMap::new(),
        );
        if let Some(url) = &self.url {
            let cfg = RemoteConfig {
                enabled: true,
                url: url.clone(),
                token: TOKEN.into(),
                ..RemoteConfig::default()
            };
            let mut client = StationClient::new(&cfg).unwrap();
            client.launch = self.limits;
            uploads.set_versions(saves.clone());
            saves.set_client(client.clone());
            saves.recover();
            uploads.start(client);
        } else {
            saves.recover();
        }
        saves
    }

    fn target(&self) -> FileTarget {
        FileTarget {
            root: self.root.clone(),
            rules: vec!["Saves/".into()],
            off_limits: OffLimits::new(
                &self.appdata,
                &self.appdata.join("games/neon"),
                &Launcher::Steam {
                    app_id: 1,
                    args: vec![],
                },
                std::slice::from_ref(&self.preset),
            ),
        }
    }

    fn launch(&self, saves: &Saves) {
        saves
            .prepare_files(
                None,
                "neon",
                self.target(),
                FileSource::Common {
                    preset: &self.preset,
                    key: PRESET,
                },
            )
            .unwrap();
    }

    /// Plays a session that leaves `slot1.sav` holding `progress`.
    fn play(&self, saves: &Saves, progress: &str) {
        self.launch(saves);
        write_tree(&self.root, &[("Saves/slot1.sav", progress)]);
        saves.finish("neon");
        assert_eq!(
            tree(&self.root),
            pairs(GUEST),
            "the station's files are back"
        );
    }

    /// What a launch starts the game on.
    fn starts_on(&self, saves: &Saves) -> String {
        self.launch(saves);
        let data = std::fs::read_to_string(self.root.join("Saves/slot1.sav")).unwrap();
        saves.finish("neon");
        data
    }

    fn copy(&self) -> PathBuf {
        self.appdata
            .join("remote/common-saves/neon")
            .join(encode_preset(PRESET))
            .join("save")
    }
}

#[test]
fn a_common_save_continues_where_the_last_player_stopped_on_every_station() {
    let (url, platform) = start_platform(Platform::default());
    let a = Station::new(Some(&url));
    let b = Station::new(Some(&url));
    let (sa, sb) = (a.start(), b.start());

    // Never saved: the package's preset.
    assert_eq!(a.starts_on(&sa), "chapter 3");
    assert!(
        platform.lock().unwrap().puts.is_empty(),
        "unchanged: nothing to upload"
    );

    a.play(&sa, "chapter 4");
    wait_for("the first version", || {
        platform.lock().unwrap().version == 1
    });
    {
        let p = platform.lock().unwrap();
        assert_eq!(
            p.puts[0]["baseVersion"], 0,
            "on top of the package's preset"
        );
        assert_eq!(p.files, Some(pairs(&[("Saves/slot1.sav", "chapter 4")])));
    }
    // The preset in the package is never touched.
    assert_eq!(
        std::fs::read_to_string(a.preset.join("Saves/slot1.sav")).unwrap(),
        "chapter 3"
    );

    // Another station picks it up.
    b.play(&sb, "chapter 5");
    wait_for("the second version", || {
        platform.lock().unwrap().version == 2
    });
    assert_eq!(platform.lock().unwrap().puts[1]["baseVersion"], 1);

    // And the first one downloads what changed.
    assert_eq!(a.starts_on(&sa), "chapter 5");
    assert_eq!(tree(&a.copy()), pairs(&[("Saves/slot1.sav", "chapter 5")]));
    let blobs = platform.lock().unwrap().blob_gets;
    // In step: nothing to download.
    assert_eq!(a.starts_on(&sa), "chapter 5");
    assert_eq!(platform.lock().unwrap().blob_gets, blobs);
}

#[test]
fn a_reset_on_the_website_starts_from_the_package_preset_again() {
    let (url, platform) = start_platform(Platform::default());
    let a = Station::new(Some(&url));
    let sa = a.start();
    a.play(&sa, "chapter 4");
    wait_for("the upload", || platform.lock().unwrap().version == 1);
    assert!(a.copy().is_dir());

    {
        let mut p = platform.lock().unwrap();
        p.version = 2;
        p.files = None;
    }
    assert_eq!(a.starts_on(&sa), "chapter 3");
    assert!(!a.copy().exists(), "no copy: the package's preset");
    a.play(&sa, "chapter 3b");
    wait_for("the upload", || platform.lock().unwrap().version == 3);
    assert_eq!(platform.lock().unwrap().puts[1]["baseVersion"], 2);
}

#[test]
fn a_launch_waits_only_so_long_for_a_common_save() {
    let (url, platform) = start_platform(Platform::default());
    let limits = LaunchLimits {
        answer: Duration::from_secs(1),
        save: Duration::from_secs(2),
    };
    let mut a = Station::new(Some(&url));
    let mut b = Station::new(Some(&url));
    (a.limits, b.limits) = (limits, limits);
    let (sa, sb) = (a.start(), b.start());
    a.play(&sa, "chapter 4");
    wait_for("the upload", || platform.lock().unwrap().version == 1);
    {
        let mut p = platform.lock().unwrap();
        p.version = 2;
        p.files = Some(pairs(&[("Saves/slot1.sav", "chapter 5")]));
    }
    for route in ["common-saves/neon?", "common-saves/neon/blobs/"] {
        platform.lock().unwrap().stalls = Some(route);
        let asked = Instant::now();
        assert_eq!(a.starts_on(&sa), "chapter 4", "its copy");
        assert_eq!(b.starts_on(&sb), "chapter 3", "the package's preset");
        let waited = asked.elapsed();
        assert!(waited < Duration::from_secs(10), "{route}: {waited:?}");
    }
    platform.lock().unwrap().stalls = None;
    assert_eq!(a.starts_on(&sa), "chapter 5");
    assert_eq!(b.starts_on(&sb), "chapter 5");
}

#[test]
fn without_the_platform_a_launch_starts_on_the_copy_or_the_preset() {
    let (url, platform) = start_platform(Platform {
        down: true,
        ..Platform::default()
    });
    let a = Station::new(Some(&url));
    let sa = a.start();
    // No copy yet: the preset, never a refusal.
    assert_eq!(a.starts_on(&sa), "chapter 3");

    // Its upload is refused for now: still the newest, and no need to ask.
    platform.lock().unwrap().put_fails = Some("503 Service Unavailable");
    a.play(&sa, "chapter 4");
    wait_for("the attempt", || !platform.lock().unwrap().puts.is_empty());
    let gets = platform.lock().unwrap().gets;
    assert_eq!(a.starts_on(&sa), "chapter 4");
    assert_eq!(
        platform.lock().unwrap().gets,
        gets,
        "a queued copy is the newest"
    );
}

#[test]
fn a_copy_the_platform_never_got_is_uploaded_rather_than_replaced() {
    let (url, platform) = start_platform(Platform {
        version: 4,
        files: Some(pairs(&[("Saves/slot1.sav", "chapter 9")])),
        ..Platform::default()
    });
    // Played while the station had no remote management.
    let a = Station::new(None);
    let offline = a.start();
    a.play(&offline, "chapter 4");
    assert_eq!(tree(&a.copy()), pairs(&[("Saves/slot1.sav", "chapter 4")]));
    assert_eq!(a.starts_on(&offline), "chapter 4", "kept on the station");
    drop(offline);

    let a = Station {
        url: Some(url),
        ..a
    };
    let sa = a.start();
    assert_eq!(a.starts_on(&sa), "chapter 4");
    wait_for("the upload", || platform.lock().unwrap().version == 5);
    let p = platform.lock().unwrap();
    assert_eq!(p.puts[0]["baseVersion"], 0);
    assert_eq!(p.files, Some(pairs(&[("Saves/slot1.sav", "chapter 4")])));
}

#[test]
fn a_game_cut_off_by_a_crash_is_collected_at_the_next_start() {
    let (url, platform) = start_platform(Platform::default());
    let a = Station::new(Some(&url));
    {
        let sa = a.start();
        a.launch(&sa);
        write_tree(&a.root, &[("Saves/slot1.sav", "chapter 4")]);
        // The launcher stops without finishing the session.
    }
    let _sa = a.start();
    assert_eq!(tree(&a.root), pairs(GUEST));
    wait_for("the upload", || platform.lock().unwrap().version == 1);
    assert_eq!(
        platform.lock().unwrap().files,
        Some(pairs(&[("Saves/slot1.sav", "chapter 4")]))
    );
}

// An empty save would become everybody's, on every station.
#[test]
fn a_save_folder_that_is_gone_does_not_empty_the_common_save() {
    let (url, platform) = start_platform(Platform {
        version: 4,
        files: Some(pairs(&[("Saves/slot1.sav", "chapter 9")])),
        ..Platform::default()
    });
    let a = Station::new(Some(&url));
    let sa = a.start();
    a.launch(&sa);
    std::fs::remove_dir_all(&a.root).unwrap();
    sa.finish("neon");
    assert_eq!(tree(&a.root), pairs(&GUEST[..1]));
    assert_eq!(a.starts_on(&sa), "chapter 9");
    std::thread::sleep(Duration::from_millis(150));
    assert!(platform.lock().unwrap().puts.is_empty());
}

#[test]
fn an_upload_the_platform_can_never_take_is_dropped_but_the_progress_stays() {
    let (url, platform) = start_platform(Platform {
        put_fails: Some("400 Bad Request"),
        ..Platform::default()
    });
    let a = Station::new(Some(&url));
    let sa = a.start();
    a.play(&sa, "chapter 4");
    wait_for("the attempt", || !platform.lock().unwrap().puts.is_empty());
    let queue = a.appdata.join("remote/uploads.jsonl");
    wait_for("the job to leave the queue", || {
        std::fs::read_to_string(&queue).map_or(true, |q| !q.contains("commonSave"))
    });
    // No longer pending: the next launch asks the platform again. It never
    // got this, so it is sent once more.
    let gets = platform.lock().unwrap().gets;
    platform.lock().unwrap().put_fails = None;
    assert_eq!(a.starts_on(&sa), "chapter 4");
    assert_eq!(platform.lock().unwrap().gets, gets + 1);
    wait_for("the upload", || platform.lock().unwrap().version == 1);
}
