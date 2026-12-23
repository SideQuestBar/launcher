// SPDX-License-Identifier: GPL-3.0-or-later
//! The launcher's log files for the web platform, when an admin asks for
//! them (MQTT `cmd/upload_logs`): every file is uploaded like a screenshot
//! (`HEAD` / `PUT /uploads/{sha256}`, so the platform's copies of older,
//! finished files are not sent again), then `POST /logs` lists them, which
//! replaces the set the platform kept for the station.
//!
//! Nothing here logs at error level: that would become an incident.

use super::client::{ApiError, StationClient};
use super::model::to_hex;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// What the platform accepts in one upload (`PUT /uploads`); a larger file
/// is sent from this far before its end.
pub const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
/// Files one `POST /logs` may list (newest first).
pub const MAX_FILES: usize = 100;
/// The longest file name it takes.
const MAX_NAME_CHARS: usize = 200;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogFileEntry {
    pub name: String,
    pub sha256: String,
    pub modified_at: String,
    pub truncated: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogsReport {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    pub files: Vec<LogFileEntry>,
}

/// The file, or its last `max` bytes from the first full line on (`true`).
/// The current log keeps growing while it is read: only what was there when
/// it was opened is sent.
pub fn read_capped(path: &Path, max: u64) -> std::io::Result<(Vec<u8>, bool)> {
    let mut file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    let start = len.saturating_sub(max);
    file.seek(SeekFrom::Start(start))?;
    let mut data = Vec::with_capacity((len - start) as usize);
    file.take(len - start).read_to_end(&mut data)?;
    if start == 0 {
        return Ok((data, false));
    }
    let cut = data.iter().position(|&b| b == b'\n').map_or(0, |i| i + 1);
    Ok((data.split_off(cut), true))
}

/// `name` with what the platform refuses in one replaced. The end stays: the
/// date there tells the files of one launcher apart.
fn platform_name(name: &str) -> String {
    let word = |c: char| c.is_ascii_alphanumeric() || "_+-".contains(c);
    let mut chars: Vec<char> = name
        .chars()
        .map(|c| if word(c) || " .".contains(c) { c } else { '_' })
        .collect();
    chars.drain(..chars.len().saturating_sub(MAX_NAME_CHARS));
    if let Some(first) = chars.first_mut().filter(|c| !word(**c)) {
        *first = '_';
    }
    chars.into_iter().collect()
}

/// The newest `MAX_FILES` of `files`, newest first.
fn newest_first(files: Vec<PathBuf>) -> Vec<(PathBuf, SystemTime)> {
    let mut dated: Vec<(PathBuf, SystemTime)> = files
        .into_iter()
        .filter_map(|p| {
            let modified = std::fs::metadata(&p).and_then(|m| m.modified()).ok()?;
            Some((p, modified))
        })
        .collect();
    dated.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.0.cmp(&a.0)));
    dated.truncate(MAX_FILES);
    dated
}

/// Uploads `files` and lists them on the platform; returns how many it sent.
/// A file that can't be read (retention removed it meanwhile) is left out;
/// a failed request stops the whole upload.
pub fn upload(
    client: &StationClient,
    files: Vec<PathBuf>,
    request_id: Option<String>,
) -> Result<usize, ApiError> {
    let mut entries = Vec::new();
    for (path, modified) in newest_first(files) {
        let Some(name) = path.file_name().and_then(|n| n.to_str()).map(platform_name) else {
            continue;
        };
        let (data, truncated) = match read_capped(&path, MAX_FILE_BYTES) {
            Ok(read) => read,
            Err(e) => {
                log::warn!("remote: cannot read the log file {}: {e}", path.display());
                continue;
            }
        };
        let sha256 = to_hex(&Sha256::digest(&data));
        if !client.has_upload(&sha256)? {
            client.put_upload_bytes(&sha256, data)?;
        }
        entries.push(LogFileEntry {
            name,
            sha256,
            modified_at: chrono::DateTime::<chrono::Utc>::from(modified)
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            truncated,
        });
    }
    let sent = entries.len();
    client.post_logs(&LogsReport {
        request_id,
        files: entries,
    })?;
    Ok(sent)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_capped_sends_small_files_whole() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.log");
        std::fs::write(&path, "one\ntwo\n").unwrap();
        assert_eq!(
            read_capped(&path, 100).unwrap(),
            (b"one\ntwo\n".to_vec(), false)
        );
        assert_eq!(
            read_capped(&path, 8).unwrap(),
            (b"one\ntwo\n".to_vec(), false)
        );
    }

    #[test]
    fn read_capped_keeps_the_end_from_a_full_line() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.log");
        std::fs::write(&path, "first line\nsecond\nthird\n").unwrap();
        // The last 10 bytes start in the middle of "second".
        assert_eq!(read_capped(&path, 10).unwrap(), (b"third\n".to_vec(), true));
        // Starting right after a newline keeps that line.
        assert_eq!(read_capped(&path, 13).unwrap(), (b"third\n".to_vec(), true));
        assert_eq!(
            read_capped(&path, 14).unwrap(),
            (b"second\nthird\n".to_vec(), true)
        );
    }

    #[test]
    fn read_capped_of_a_missing_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        assert!(read_capped(&dir.path().join("gone.log"), 10).is_err());
    }

    #[test]
    fn newest_first_orders_and_limits() {
        let dir = tempfile::tempdir().unwrap();
        let mut paths = Vec::new();
        for i in 0..(MAX_FILES + 2) {
            let p = dir.path().join(format!("l-{i:03}.log"));
            std::fs::write(&p, "x").unwrap();
            let t = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000 + i as u64);
            std::fs::File::options()
                .write(true)
                .open(&p)
                .unwrap()
                .set_modified(t)
                .unwrap();
            paths.push(p);
        }
        paths.push(dir.path().join("missing.log"));
        let picked = newest_first(paths);
        assert_eq!(picked.len(), MAX_FILES);
        assert!(picked[0].0.ends_with(format!("l-{:03}.log", MAX_FILES + 1)));
        assert!(picked.last().unwrap().0.ends_with("l-002.log"));
    }
}
