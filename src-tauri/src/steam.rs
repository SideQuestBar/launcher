// SPDX-License-Identifier: GPL-3.0-or-later
//! Steam install discovery and `appmanifest_<id>.acf` parsing.
//!
//! Used by the Steam launcher path to read Steam's `StateAppRunning` flag
//! for a given app id without needing a process to attach to. The flag is
//! set by Steam itself when a game starts (regardless of whether it's
//! native, Proton-wrapped, or running inside the pressure-vessel
//! container), which makes it a useful signal for *discovering* that a
//! launch succeeded. Exit detection is PID-based instead - see
//! `game_process/launchers.rs` for why the flag can't be trusted there
//! (Steam can leave it stale after crashes or when Steam itself is killed).
//!
//! We deliberately implement the smallest possible VDF parser inline rather
//! than pulling in a `vdf` crate - the two fields we read (`"path"` for
//! library folders and `"StateFlags"` for app state) are simple
//! `"key"\t"value"` lines that don't need a real KV-tree parser.

use std::path::{Path, PathBuf};

/// `StateAppRunning` bit (value 64) inside `appmanifest_<id>.acf` `StateFlags`.
/// See: <https://github.com/lutris/lutris/blob/master/lutris/util/steam/appmanifest.py>
const STATE_APP_RUNNING: u32 = 64;

/// Returns candidate Steam data directories, in priority order, that
/// actually exist on disk. Mirrors Lutris's `STEAM_DATA_DIRS` so
/// non-default installs (Flatpak, Snap, Debian-packaged) are picked up
/// without configuration.
pub fn steam_data_dirs() -> Vec<PathBuf> {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return Vec::new();
    };
    let candidates = [
        ".steam/steam",
        ".steam/root",
        ".local/share/Steam",
        ".var/app/com.valvesoftware.Steam/data/Steam",
        ".var/app/com.valvesoftware.Steam/.local/share/Steam",
        "snap/steam/common/.local/share/Steam",
        "snap/steam/common/.steam/steam",
    ];
    let mut seen: Vec<PathBuf> = Vec::new();
    for rel in candidates {
        let path = home.join(rel);
        if !path.exists() {
            continue;
        }
        let canonical = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if !seen.contains(&canonical) {
            seen.push(canonical);
        }
    }
    seen
}

/// Returns every `steamapps/` directory across all configured Steam library
/// folders. Walks `libraryfolders.vdf` for each detected Steam install so
/// games on secondary drives are also reachable.
pub fn steamapps_dirs() -> Vec<PathBuf> {
    let mut result: Vec<PathBuf> = Vec::new();
    for data_dir in steam_data_dirs() {
        let primary = data_dir.join("steamapps");
        if primary.exists() && !result.contains(&primary) {
            result.push(primary.clone());
        }
        let libs_vdf = primary.join("libraryfolders.vdf");
        if let Ok(contents) = std::fs::read_to_string(&libs_vdf) {
            for path in parse_libraryfolders_paths(&contents) {
                let lib_steamapps = Path::new(&path).join("steamapps");
                if lib_steamapps.exists() && !result.contains(&lib_steamapps) {
                    result.push(lib_steamapps);
                }
            }
        }
    }
    result
}

/// Locates `appmanifest_<app_id>.acf` across every known Steam library
/// folder. Returns `None` if the game isn't installed (or Steam isn't
/// installed at all), in which case callers should fall back to PID-based
/// monitoring only.
pub fn find_appmanifest(app_id: u64) -> Option<PathBuf> {
    let filename = format!("appmanifest_{app_id}.acf");
    for dir in steamapps_dirs() {
        let candidate = dir.join(&filename);
        if candidate.exists() {
            return Some(candidate);
        }
    }
    None
}

/// Steam app ids with an `appmanifest_<id>.acf` in any known library folder,
/// sorted and de-duplicated. Reported by remote management so the web
/// platform knows which Steam games a station can launch.
pub fn installed_app_ids() -> Vec<u64> {
    let mut ids: Vec<u64> = steamapps_dirs()
        .iter()
        .filter_map(|dir| std::fs::read_dir(dir).ok())
        .flat_map(|entries| entries.flatten())
        .filter_map(|e| e.file_name().to_str().and_then(appmanifest_app_id))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// `appmanifest_504230.acf` → `504230`.
fn appmanifest_app_id(file_name: &str) -> Option<u64> {
    file_name
        .strip_prefix("appmanifest_")?
        .strip_suffix(".acf")?
        .parse()
        .ok()
        .filter(|id| *id != 0)
}

/// Reads the `StateAppRunning` (bit 6, value 64) flag from an appmanifest.
///
/// - `Some(true)`  - Steam currently considers this app running.
/// - `Some(false)` - Steam considers it not running.
/// - `None`        - file unreadable, or `StateFlags` line missing/malformed
///   (treat as "unknown"; callers should consult PID-based signals).
pub fn read_app_running(manifest_path: &Path) -> Option<bool> {
    let contents = std::fs::read_to_string(manifest_path).ok()?;
    parse_state_flags(&contents).map(|flags| flags & STATE_APP_RUNNING != 0)
}

/// Extracts every `"path"\t"<value>"` line from a libraryfolders.vdf.
fn parse_libraryfolders_paths(vdf: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in vdf.lines() {
        if let Some(value) = extract_quoted_value(line.trim_start(), "\"path\"") {
            out.push(value);
        }
    }
    out
}

/// Extracts the `"StateFlags"` integer from an appmanifest VDF.
fn parse_state_flags(vdf: &str) -> Option<u32> {
    for line in vdf.lines() {
        if let Some(value) = extract_quoted_value(line.trim_start(), "\"StateFlags\"") {
            return value.parse().ok();
        }
    }
    None
}

/// Helper: from a line like `"<key>"\t"<value>"`, return `<value>` if the
/// line begins with `key`. Tolerates arbitrary whitespace between tokens
/// (Steam writes tabs but third-party tools sometimes write spaces).
fn extract_quoted_value(line: &str, key: &str) -> Option<String> {
    let rest = line.strip_prefix(key)?;
    let after_open_quote = rest.find('"')? + 1;
    let close = rest[after_open_quote..].find('"')?;
    Some(rest[after_open_quote..after_open_quote + close].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    // StateFlags is a bitfield. The test fixtures use:
    //   70 = 0b1000110 = FullyInstalled (4) | UpdateRequired (2) | AppRunning (64)
    //    4 = 0b0000100 = FullyInstalled (4), no AppRunning bit
    #[test]
    fn parses_app_running_set() {
        let acf = r#""AppState"
{
    "appid"        "480"
    "name"         "Spacewar"
    "StateFlags"   "70"
}"#;
        assert_eq!(parse_state_flags(acf), Some(70));
    }

    #[test]
    fn parses_app_running_clear() {
        let acf = r#""AppState"
{
    "appid"        "480"
    "StateFlags"   "4"
}"#;
        assert_eq!(parse_state_flags(acf), Some(4));
    }

    #[test]
    fn missing_state_flags_returns_none() {
        let acf = r#""AppState"
{
    "appid"        "480"
}"#;
        assert_eq!(parse_state_flags(acf), None);
    }

    #[test]
    fn parses_libraryfolders_paths() {
        let vdf = r#""libraryfolders"
{
    "0"
    {
        "path"        "/home/user/.local/share/Steam"
        "label"       ""
    }
    "1"
    {
        "path"        "/mnt/games/SteamLibrary"
        "label"       "Games SSD"
    }
}"#;
        assert_eq!(
            parse_libraryfolders_paths(vdf),
            vec![
                "/home/user/.local/share/Steam".to_string(),
                "/mnt/games/SteamLibrary".to_string(),
            ]
        );
    }

    #[test]
    fn extract_quoted_value_handles_whitespace_variants() {
        assert_eq!(
            extract_quoted_value("\"StateFlags\"\t\"70\"", "\"StateFlags\""),
            Some("70".to_string())
        );
        assert_eq!(
            extract_quoted_value("\"StateFlags\"   \"70\"", "\"StateFlags\""),
            Some("70".to_string())
        );
    }

    #[test]
    fn appmanifest_app_id_parses_only_manifest_file_names() {
        assert_eq!(appmanifest_app_id("appmanifest_504230.acf"), Some(504230));
        assert_eq!(appmanifest_app_id("appmanifest_0.acf"), None);
        assert_eq!(appmanifest_app_id("appmanifest_x.acf"), None);
        assert_eq!(appmanifest_app_id("appmanifest_480.acf.tmp"), None);
        assert_eq!(appmanifest_app_id("libraryfolders.vdf"), None);
    }

    #[test]
    fn extract_quoted_value_rejects_wrong_key() {
        assert_eq!(
            extract_quoted_value("\"appid\" \"480\"", "\"StateFlags\""),
            None
        );
    }
}
