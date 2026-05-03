// SPDX-License-Identifier: GPL-3.0-or-later
//! Minimal edits of an emulator's INI settings file: read one key, set or
//! remove one key, leave every other byte alone. PCSX2 and DuckStation both
//! write `Key = Value` lines under `[Section]` headers.

fn section_name(line: &str) -> Option<&str> {
    let t = line.trim();
    t.strip_prefix('[')?.strip_suffix(']').map(str::trim)
}

fn key_of(line: &str) -> Option<&str> {
    let t = line.trim_start();
    if t.starts_with(';') || t.starts_with('#') {
        return None;
    }
    t.split_once('=').map(|(k, _)| k.trim())
}

/// Line ranges of `section`: (index of the header, index after the last line).
fn section_span(lines: &[&str], section: &str) -> Option<(usize, usize)> {
    let start = lines
        .iter()
        .position(|l| section_name(l).is_some_and(|n| n == section))?;
    let end = lines[start + 1..]
        .iter()
        .position(|l| section_name(l).is_some())
        .map_or(lines.len(), |i| start + 1 + i);
    Some((start, end))
}

pub fn get_value(text: &str, section: &str, key: &str) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    let (start, end) = section_span(&lines, section)?;
    lines[start + 1..end]
        .iter()
        .find(|l| key_of(l) == Some(key))
        .and_then(|l| l.split_once('='))
        .map(|(_, v)| v.trim().to_string())
}

/// `text` with `key` in `section` set to `value`, or removed for `None`.
/// The section is appended when it doesn't exist yet.
pub fn set_value(text: &str, section: &str, key: &str, value: Option<&str>) -> String {
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = text.lines().map(String::from).collect();
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    let entry = value.map(|v| format!("{key} = {v}"));

    match section_span(&refs, section) {
        Some((start, end)) => {
            let found = (start + 1..end).find(|&i| key_of(&lines[i]) == Some(key));
            match (found, entry) {
                (Some(i), Some(e)) => lines[i] = e,
                (Some(i), None) => {
                    lines.remove(i);
                }
                (None, Some(e)) => {
                    // After the section's last non-blank line, so the blank
                    // separator before the next section stays where it was.
                    let last = (start..end)
                        .rev()
                        .find(|&i| !lines[i].trim().is_empty())
                        .unwrap_or(start);
                    lines.insert(last + 1, e);
                }
                (None, None) => {}
            }
        }
        None => {
            if let Some(e) = entry {
                if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                    lines.push(String::new());
                }
                lines.push(format!("[{section}]"));
                lines.push(e);
            }
        }
    }
    let mut out = lines.join(newline);
    if !lines.is_empty() {
        out.push_str(newline);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const PCSX2: &str = "[UI]\nSettingsVersion = 1\n\n[Folders]\nBios = bios\nMemoryCards = memcards\nLogs = logs\n\n[EmuCore]\nCdvdVerboseReads = false\n";

    #[test]
    fn reads_a_key_of_the_right_section_only() {
        assert_eq!(
            get_value(PCSX2, "Folders", "MemoryCards").as_deref(),
            Some("memcards")
        );
        assert_eq!(get_value(PCSX2, "EmuCore", "MemoryCards"), None);
        assert_eq!(get_value(PCSX2, "Nope", "MemoryCards"), None);
        assert_eq!(
            get_value("[A]\nKey=  spaced value  \n", "A", "Key").as_deref(),
            Some("spaced value")
        );
    }

    #[test]
    fn replaces_only_the_key_line() {
        let out = set_value(PCSX2, "Folders", "MemoryCards", Some("/data/p/ico"));
        assert_eq!(
            out,
            PCSX2.replace("MemoryCards = memcards", "MemoryCards = /data/p/ico")
        );
        assert_eq!(
            get_value(&out, "Folders", "MemoryCards").as_deref(),
            Some("/data/p/ico")
        );
    }

    #[test]
    fn inserts_a_missing_key_at_the_end_of_its_section() {
        let text = "[MemoryCards]\nCard1Type = PerGameTitle\n\n[Other]\nX = 1\n";
        let out = set_value(text, "MemoryCards", "Directory", Some("/x"));
        assert_eq!(
            out,
            "[MemoryCards]\nCard1Type = PerGameTitle\nDirectory = /x\n\n[Other]\nX = 1\n"
        );
    }

    #[test]
    fn appends_a_missing_section() {
        let out = set_value("[A]\nB = 1\n", "MemoryCards", "Directory", Some("/x"));
        assert_eq!(out, "[A]\nB = 1\n\n[MemoryCards]\nDirectory = /x\n");
        assert_eq!(
            set_value("", "S", "K", Some("v")),
            "[S]\nK = v\n",
            "empty file"
        );
    }

    #[test]
    fn removes_a_key_and_ignores_removing_a_missing_one() {
        let out = set_value(PCSX2, "Folders", "MemoryCards", None);
        assert!(!out.contains("MemoryCards"));
        assert!(out.contains("Bios = bios\nLogs = logs"));
        assert_eq!(set_value(PCSX2, "Nope", "K", None), PCSX2);
    }

    #[test]
    fn keeps_crlf_line_endings_and_skips_comments() {
        let text = "[S]\r\n; K = commented\r\nK = 1\r\n";
        let out = set_value(text, "S", "K", Some("2"));
        assert_eq!(out, "[S]\r\n; K = commented\r\nK = 2\r\n");
    }
}
