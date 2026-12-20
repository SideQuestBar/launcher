// SPDX-License-Identifier: GPL-3.0-or-later
//! Sending the launcher's log files (`cmd/upload_logs`) against a mock web
//! platform: `HEAD` / `PUT /uploads/{sha256}`, then `POST /logs`.

use sha2::{Digest, Sha256};
use sidequest_launcher_lib::config::RemoteConfig;
use sidequest_launcher_lib::remote::client::StationClient;
use sidequest_launcher_lib::remote::logs;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

const TOKEN: &str = "sls_integration";

#[derive(Default)]
struct Platform {
    uploads: HashMap<String, Vec<u8>>,
    puts: u32,
    reports: Vec<serde_json::Value>,
}

fn sha(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn handle(stream: &mut TcpStream, st: &Arc<Mutex<Platform>>) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return;
    }
    let mut parts = line.split_whitespace();
    let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let mut headers = HashMap::new();
    loop {
        let mut h = String::new();
        reader.read_line(&mut h).unwrap();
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
    reader.read_exact(&mut body).unwrap();

    let mut p = st.lock().unwrap();
    let status =
        if headers.get("authorization").map(String::as_str) != Some(&format!("Bearer {TOKEN}")) {
            "401 Unauthorized"
        } else {
            let route = path.trim_start_matches("/api/station/v1/");
            match (method, route) {
                ("HEAD", r) if r.starts_with("uploads/") => {
                    if p.uploads.contains_key(&r["uploads/".len()..]) {
                        "200 OK"
                    } else {
                        "404 Not Found"
                    }
                }
                ("PUT", r) if r.starts_with("uploads/") => {
                    let hash = &r["uploads/".len()..];
                    assert_eq!(sha(&body), hash, "the bytes match their hash");
                    p.puts += 1;
                    p.uploads.insert(hash.to_string(), body);
                    "201 Created"
                }
                ("POST", "logs") => {
                    p.reports.push(serde_json::from_slice(&body).unwrap());
                    "200 OK"
                }
                _ => "404 Not Found",
            }
        };
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{{}}"
    );
}

fn start_platform() -> (String, Arc<Mutex<Platform>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let state = Arc::new(Mutex::new(Platform::default()));
    let st = Arc::clone(&state);
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let st = Arc::clone(&st);
            std::thread::spawn(move || handle(&mut stream, &st));
        }
    });
    (url, state)
}

fn client(url: &str) -> StationClient {
    StationClient::new(&RemoteConfig {
        enabled: true,
        url: url.into(),
        token: TOKEN.into(),
        ..RemoteConfig::default()
    })
    .unwrap()
}

#[test]
fn sends_every_file_once_and_lists_them() {
    let (url, platform) = start_platform();
    let client = client(&url);
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("sidequest-launcher-20261219-090000.log");
    let current = dir.path().join("sidequest-launcher-20261220-101500.log");
    std::fs::write(&old, "2026-12-19 09:00:00.000 [INFO] x: old run\n").unwrap();
    std::fs::write(&current, "2026-12-20 10:15:00.000 [INFO] x: this run\n").unwrap();
    let past = std::time::SystemTime::now() - std::time::Duration::from_secs(86_400);
    std::fs::File::options()
        .write(true)
        .open(&old)
        .unwrap()
        .set_modified(past)
        .unwrap();
    let gone = dir.path().join("sidequest-launcher-20261218-090000.log");

    let sent = logs::upload(
        &client,
        vec![old.clone(), current.clone(), gone],
        Some("req-1".into()),
    )
    .unwrap();
    assert_eq!(sent, 2);
    {
        let p = platform.lock().unwrap();
        assert_eq!(p.puts, 2);
        let report = &p.reports[0];
        assert_eq!(report["requestId"], "req-1");
        let files = report["files"].as_array().unwrap();
        assert_eq!(files[0]["name"], "sidequest-launcher-20261220-101500.log");
        assert_eq!(files[1]["name"], "sidequest-launcher-20261219-090000.log");
        assert_eq!(files[0]["truncated"], false);
        assert_eq!(
            p.uploads[files[0]["sha256"].as_str().unwrap()],
            std::fs::read(&current).unwrap()
        );
        assert!(files[1]["modifiedAt"].as_str().unwrap().ends_with('Z'));
    }

    // The current file grew; the old one is already on the platform.
    std::fs::OpenOptions::new()
        .append(true)
        .open(&current)
        .unwrap()
        .write_all(b"2026-12-20 10:16:00.000 [WARN] x: later\n")
        .unwrap();
    logs::upload(&client, vec![old, current], None).unwrap();
    let p = platform.lock().unwrap();
    assert_eq!(p.puts, 3, "only the grown file is sent again");
    assert!(p.reports[1].get("requestId").is_none());
}

#[test]
fn a_refused_upload_lists_nothing() {
    let (url, platform) = start_platform();
    let wrong_token = StationClient::new(&RemoteConfig {
        enabled: true,
        url,
        token: "sls_wrong".into(),
        ..RemoteConfig::default()
    })
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("sidequest-launcher.log");
    std::fs::write(&file, "x\n").unwrap();
    assert!(logs::upload(&wrong_token, vec![file], None).is_err());
    assert!(platform.lock().unwrap().reports.is_empty());
}
