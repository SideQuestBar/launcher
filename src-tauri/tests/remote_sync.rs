// SPDX-License-Identifier: GPL-3.0-or-later
//! Remote management against a tiny in-process HTTP server (std
//! `TcpListener`, no external network): deployment + ETag, blob downloads
//! resumed with `Range`, boot-time apply, status and session uploads.

use sha2::{Digest, Sha256};
use sidequest_launcher_lib::config::{CategoryConfig, RemoteConfig};
use sidequest_launcher_lib::games::load_library;
use sidequest_launcher_lib::remote::client::StationClient;
use sidequest_launcher_lib::remote::model::{
    read_json, AppliedDeployment, RemotePaths, StagedDeployment,
};
use sidequest_launcher_lib::remote::sessions::SessionRecord;
use sidequest_launcher_lib::remote::sync::{sync, SyncOutcome};
use sidequest_launcher_lib::remote::{apply, boot, effective_categories};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::sync::{Arc, Mutex};
use tempfile::TempDir;

const TOKEN: &str = "sls_integration";

fn sha(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[derive(Debug, Clone)]
struct Request {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

#[derive(Default)]
struct ServerState {
    deployment: String,
    revision: String,
    blobs: HashMap<String, Vec<u8>>,
    /// Blob whose first download is cut off half way.
    truncate_once: Option<String>,
    requests: Vec<Request>,
}

struct Server {
    url: String,
    state: Arc<Mutex<ServerState>>,
}

fn read_request(stream: &mut TcpStream) -> Option<Request> {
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
    Some(Request {
        method,
        path,
        headers,
        body,
    })
}

fn respond(stream: &mut TcpStream, status: &str, headers: &[(&str, String)], body: &[u8]) {
    let mut out = format!("HTTP/1.1 {status}\r\nConnection: close\r\n");
    for (k, v) in headers {
        out.push_str(&format!("{k}: {v}\r\n"));
    }
    out.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
    let _ = stream.write_all(out.as_bytes());
    let _ = stream.write_all(body);
}

fn handle(stream: &mut TcpStream, state: &Arc<Mutex<ServerState>>) {
    let Some(req) = read_request(stream) else {
        return;
    };
    let mut st = state.lock().unwrap();
    st.requests.push(req.clone());
    if req.headers.get("authorization").map(String::as_str) != Some(&format!("Bearer {TOKEN}")) {
        respond(
            stream,
            "401 Unauthorized",
            &[],
            b"{\"message\":\"Unknown station token\"}",
        );
        return;
    }
    let route = req.path.trim_start_matches("/api/station/v1/");
    match (req.method.as_str(), route) {
        ("GET", "deployment") => {
            let etag = format!("\"{}\"", st.revision);
            if req.headers.get("if-none-match") == Some(&etag) {
                respond(stream, "304 Not Modified", &[("ETag", etag)], b"");
            } else {
                let body = st.deployment.clone();
                respond(
                    stream,
                    "200 OK",
                    &[("ETag", etag), ("Content-Type", "application/json".into())],
                    body.as_bytes(),
                );
            }
        }
        ("GET", r) if r.starts_with("blobs/") => {
            let hash = &r["blobs/".len()..];
            let Some(data) = st.blobs.get(hash).cloned() else {
                respond(stream, "404 Not Found", &[], b"");
                return;
            };
            let start: usize = req
                .headers
                .get("range")
                .and_then(|r| r.strip_prefix("bytes="))
                .and_then(|r| r.strip_suffix('-'))
                .and_then(|n| n.parse().ok())
                .unwrap_or(0);
            if st.truncate_once.as_deref() == Some(hash) {
                st.truncate_once = None;
                // Announce the full length, send half, hang up.
                let head = format!(
                    "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
                    data.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&data[..data.len() / 2]);
                return;
            }
            if start > 0 {
                let range = format!("bytes {}-{}/{}", start, data.len() - 1, data.len());
                respond(
                    stream,
                    "206 Partial Content",
                    &[("Content-Range", range)],
                    &data[start..],
                );
            } else {
                respond(stream, "200 OK", &[], &data);
            }
        }
        ("POST", "status") => respond(stream, "200 OK", &[], br#"{"ok":true}"#),
        ("POST", "sessions") => {
            let v: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
            let n = v["sessions"].as_array().unwrap().len();
            respond(
                stream,
                "200 OK",
                &[],
                format!("{{\"accepted\":{n}}}").as_bytes(),
            );
        }
        _ => respond(stream, "404 Not Found", &[], b""),
    }
}

fn start_server(state: ServerState) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let state = Arc::new(Mutex::new(state));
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
    Server { url, state }
}

fn cfg(url: &str, token: &str) -> RemoteConfig {
    RemoteConfig {
        enabled: true,
        url: url.into(),
        token: token.into(),
        ..RemoteConfig::default()
    }
}

const MANIFEST: &str = "title: Celeste\ndeveloper: EXOK\nplayers: 1\nreleaseDate: 2018\n\
launchers:\n  - type: executable\n    path: run.sh\n";

/// A deployment JSON for `files` = (path, data, mode) of package `celeste`.
fn deployment(revision: &str, files: &[(&str, &[u8], u32)]) -> (String, HashMap<String, Vec<u8>>) {
    let mut blobs = HashMap::new();
    let entries: Vec<serde_json::Value> = files
        .iter()
        .map(|(path, data, mode)| {
            blobs.insert(sha(data), data.to_vec());
            serde_json::json!({ "path": path, "sha256": sha(data), "size": data.len(), "mode": mode })
        })
        .collect();
    let dep = serde_json::json!({
        "revision": revision,
        "generatedAt": "2026-10-23T21:00:00.000Z",
        "categories": [{ "id": "party", "label": "Party games", "games": ["celeste"] }],
        "games": [{ "id": "celeste", "version": format!("v-{revision}"), "files": entries }],
    });
    (dep.to_string(), blobs)
}

// INT-REMOTE-01: sync → interrupted download → resumed with Range → staged
// → applied at "boot" → library and categories come from the deployment.
#[test]
fn full_sync_resume_apply_cycle() {
    let big: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    let (dep, blobs) = deployment(
        "rev1",
        &[
            ("manifest.yaml", MANIFEST.as_bytes(), 0o644),
            ("run.sh", b"#!/bin/sh\nexit 0\n", 0o755),
            ("data/big.pak", &big, 0o644),
        ],
    );
    let server = start_server(ServerState {
        deployment: dep,
        revision: "rev1".into(),
        blobs,
        truncate_once: Some(sha(&big)),
        ..ServerState::default()
    });

    let dir = TempDir::new().unwrap();
    let appdata = dir.path().join("appdata");
    let games = appdata.join("games");
    std::fs::create_dir_all(games.join("local")).unwrap();
    std::fs::write(games.join("local/manifest.yaml"), MANIFEST).unwrap();
    let paths = RemotePaths::new(&appdata, &games);
    let client = StationClient::new(&cfg(&server.url, TOKEN)).unwrap();

    // 1st attempt: the big blob is cut off - nothing staged, part kept.
    let err = sync(&client, &paths, None, &mut |_| {}).unwrap_err();
    assert!(err.contains(&sha(&big)), "{err}");
    assert!(!paths.staged_json().exists());
    let part = paths.downloads_dir().join(format!("{}.part", sha(&big)));
    let partial = std::fs::metadata(&part).unwrap().len();
    assert!(partial > 0 && partial < big.len() as u64);

    // 2nd attempt resumes with Range and stages everything.
    let mut last = (0, 0);
    let out = sync(&client, &paths, None, &mut |p| {
        last = (p.bytes_done, p.bytes_total)
    })
    .unwrap();
    assert!(matches!(out, SyncOutcome::Staged { ref revision, .. } if revision == "rev1"));
    assert_eq!(last.0, last.1);
    {
        let st = server.state.lock().unwrap();
        let ranged: Vec<_> = st
            .requests
            .iter()
            .filter_map(|r| r.headers.get("range"))
            .collect();
        assert_eq!(ranged, vec![&format!("bytes={partial}-")]);
    }
    let staged: StagedDeployment = read_json(&paths.staged_json()).unwrap().unwrap();
    assert_eq!(staged.staged_packages, vec!["celeste"]);
    // games/ itself is untouched until the next boot.
    assert!(!games.join("celeste").exists());

    // "Next boot": the staged deployment is applied before the library loads.
    let remote_cfg = cfg(&server.url, TOKEN);
    let b = boot(&remote_cfg, &appdata, &games).unwrap();
    assert_eq!(b.applied().unwrap().revision, "rev1");
    assert_eq!(
        std::fs::read(games.join("celeste/data/big.pak")).unwrap(),
        big
    );
    let mode = std::fs::metadata(games.join("celeste/run.sh"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o755);

    let configured = vec![CategoryConfig {
        id: None,
        label: "Local".into(),
        games: vec!["local".into()],
        launch_options: Default::default(),
        launch_option_numbers: Default::default(),
    }];
    let cats = effective_categories(Some(&b), &configured);
    let lib = load_library(&games, &cats);
    let ids: Vec<_> = lib.games.iter().map(|g| g.id.as_str()).collect();
    assert_eq!(ids, vec!["celeste", "local"]);
    assert_eq!(lib.categories.len(), 1);
    assert_eq!(lib.categories[0].id, "party");
    assert_eq!(lib.categories[0].game_ids, vec!["celeste"]);
    let applied: AppliedDeployment = read_json(&paths.applied_json()).unwrap().unwrap();
    assert!(applied.is_managed("celeste") && !applied.is_managed("local"));

    // Boot again: nothing staged, no-op.
    assert_eq!(apply::apply_pending(&paths).newly_applied, None);

    // Later sync: If-None-Match carries the applied revision → 304.
    assert_eq!(
        sync(&client, &paths, Some(&applied), &mut |_| {}).unwrap(),
        SyncOutcome::Unchanged
    );
    let st = server.state.lock().unwrap();
    let last_dep = st
        .requests
        .iter()
        .rev()
        .find(|r| r.path.ends_with("/deployment"))
        .unwrap();
    assert_eq!(last_dep.headers["if-none-match"], "\"rev1\"");
}

// INT-REMOTE-02: status and sessions are posted with the bearer token.
#[test]
fn status_and_sessions_are_uploaded() {
    let server = start_server(ServerState::default());
    let client = StationClient::new(&cfg(&server.url, TOKEN)).unwrap();
    client
        .post_status(&serde_json::json!({ "launcherVersion": "1.0.0" }))
        .unwrap();
    let session = SessionRecord {
        id: "3b8e3c2a-5b0e-4a51-9b4f-0f5c2a1e7d10".into(),
        game_id: "celeste".into(),
        launch_option: 1,
        started_at: "2026-10-23T19:00:00.000Z".into(),
        ended_at: "2026-10-23T19:24:10.000Z".into(),
        duration_secs: 1450,
        controllers_at_start: 2,
        controllers_max: 3,
        revision: None,
        session_id: None,
        tries: vec![1000, 450],
    };
    assert_eq!(
        client.post_sessions(&[session.clone(), session]).unwrap(),
        2
    );

    let st = server.state.lock().unwrap();
    let paths: Vec<_> = st.requests.iter().map(|r| r.path.as_str()).collect();
    assert_eq!(
        paths,
        vec!["/api/station/v1/status", "/api/station/v1/sessions"]
    );
    let body: serde_json::Value = serde_json::from_slice(&st.requests[1].body).unwrap();
    assert_eq!(body["sessions"][0]["gameId"], "celeste");
    assert_eq!(body["sessions"][0]["durationSecs"], 1450);
    assert_eq!(body["sessions"][0]["tries"], serde_json::json!([1000, 450]));
}

// INT-REMOTE-03: a revoked token surfaces as a 401 error without the token.
#[test]
fn unknown_token_is_reported_without_leaking_it() {
    let server = start_server(ServerState::default());
    let dir = TempDir::new().unwrap();
    let paths = RemotePaths::new(dir.path(), &dir.path().join("games"));
    let client = StationClient::new(&cfg(&server.url, "sls_wrong_secret")).unwrap();
    let err = sync(&client, &paths, None, &mut |_| {}).unwrap_err();
    assert!(err.contains("401"), "{err}");
    assert!(!err.contains("sls_wrong_secret"), "{err}");
    assert!(!paths.dir.exists() && !paths.staging.exists());
}
