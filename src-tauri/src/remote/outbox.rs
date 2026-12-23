// SPDX-License-Identifier: GPL-3.0-or-later
//! Durable append-only JSONL queue of records waiting for the platform.
//!
//! One JSON object per line, fsynced on append. A record leaves the file only
//! once the server accepted it ([`JsonlOutbox::ack`]), so queued work
//! survives network outages, crashes and reboots. Used for game sessions,
//! screenshots and memory-card uploads.

use super::model::write_atomic;
use crate::util::lock_or_recover;
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::collections::HashSet;
use std::io::{Read, Seek, SeekFrom, Write};
use std::marker::PhantomData;
use std::path::PathBuf;
use std::sync::Mutex;

pub trait OutboxRecord: Serialize + DeserializeOwned {
    /// The dedupe key the server and [`JsonlOutbox::ack`] use.
    fn record_id(&self) -> &str;
}

pub struct JsonlOutbox<T> {
    path: PathBuf,
    lock: Mutex<()>,
    _record: PhantomData<fn() -> T>,
}

impl<T: OutboxRecord> JsonlOutbox<T> {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            lock: Mutex::new(()),
            _record: PhantomData,
        }
    }

    pub fn append(&self, record: &T) -> std::io::Result<()> {
        let mut line = serde_json::to_vec(record).map_err(std::io::Error::other)?;
        line.push(b'\n');
        let _guard = lock_or_recover(&self.lock);
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .read(true)
            .append(true)
            .open(&self.path)?;
        // A power cut can leave a torn last line without its newline; start
        // on a fresh line so it doesn't swallow this record too.
        let len = f.metadata()?.len();
        if len > 0 {
            let mut last = [0u8; 1];
            f.seek(SeekFrom::Start(len - 1))?;
            f.read_exact(&mut last)?;
            if last[0] != b'\n' {
                f.write_all(b"\n")?;
            }
        }
        f.write_all(&line)?;
        f.sync_all()
    }

    fn read_all(&self) -> std::io::Result<Vec<T>> {
        let content = match std::fs::read(&self.path) {
            Ok(c) => c,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        // As bytes: a line torn inside a character must not take the others
        // with it.
        Ok(content
            .split(|b| *b == b'\n')
            .filter(|l| !l.trim_ascii().is_empty())
            .filter_map(|l| match serde_json::from_slice(l) {
                Ok(r) => Some(r),
                Err(e) => {
                    log::warn!(
                        "remote: dropping unreadable line of {}: {e}",
                        self.path.display()
                    );
                    None
                }
            })
            .collect())
    }

    /// Up to `limit` of the oldest records.
    pub fn pending(&self, limit: usize) -> std::io::Result<Vec<T>> {
        let _guard = lock_or_recover(&self.lock);
        let mut all = self.read_all()?;
        all.truncate(limit);
        Ok(all)
    }

    pub fn len(&self) -> usize {
        let _guard = lock_or_recover(&self.lock);
        self.read_all().map(|v| v.len()).unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Drops the records the server accepted. Records appended meanwhile are
    /// kept: the file is re-read under the lock before it is rewritten.
    pub fn ack(&self, ids: &HashSet<String>) -> std::io::Result<()> {
        let _guard = lock_or_recover(&self.lock);
        let remaining: Vec<T> = self
            .read_all()?
            .into_iter()
            .filter(|r| !ids.contains(r.record_id()))
            .collect();
        if remaining.is_empty() {
            return match std::fs::remove_file(&self.path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        let mut out = Vec::new();
        for r in &remaining {
            serde_json::to_writer(&mut out, r).map_err(std::io::Error::other)?;
            out.push(b'\n');
        }
        write_atomic(&self.path, &out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::{Deserialize, Serialize};

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Line {
        id: String,
        text: String,
    }

    impl OutboxRecord for Line {
        fn record_id(&self) -> &str {
            &self.id
        }
    }

    #[test]
    fn a_line_cut_inside_a_character_costs_only_that_line() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("queue.jsonl");
        let outbox = JsonlOutbox::new(path.clone());
        let line = |id: &str| Line {
            id: id.into(),
            text: "Pokémon 🎮".into(),
        };
        outbox.append(&line("a")).unwrap();
        outbox.append(&line("b")).unwrap();
        let whole = std::fs::read(&path).unwrap();
        // The line ends in the emoji's four bytes, `"}` and a line break.
        std::fs::write(&path, &whole[..whole.len() - 5]).unwrap();
        outbox.append(&line("c")).unwrap();

        assert_eq!(outbox.pending(10).unwrap(), [line("a"), line("c")]);
        assert_eq!(outbox.len(), 2);
        outbox.ack(&["a".to_string()].into()).unwrap();
        assert_eq!(outbox.pending(10).unwrap(), [line("c")]);
    }
}
