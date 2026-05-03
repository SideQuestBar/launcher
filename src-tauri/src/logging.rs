// SPDX-License-Identifier: GPL-3.0-or-later
//! Logging setup for the launcher.
//!
//! Logging is unified across Rust and SolidJS through `tauri-plugin-log`:
//! both `log::info!()` calls in the Rust backend and `log.info()` calls in
//! the SolidJS frontend land in the same stderr + file pipeline. Frontend
//! logs forward over IPC into the host `log` crate, so they pick up the
//! same level filter and formatter as backend logs.
//!
//! Level resolution order (highest priority first):
//!   1. `--log-level <LEVEL>` CLI flag
//!   2. `SIDELAUNCHER_LOG_LEVEL` environment variable
//!   3. `RUST_LOG` environment variable
//!   4. `logging.level` field in `config.yaml`
//!   5. compiled-in default (`info`)
//!
//! ## Log files
//!
//! The launcher writes one log file per launch with a timestamp suffix -
//! e.g. `sidequest-launcher-20260522-194523.log` - under the app data
//! directory by default, or alongside `logging.file` in config.yaml if
//! you supplied an explicit path.
//!
//! On every launch the log directory is also scanned and any file matching
//! the same basename pattern whose mtime is older than
//! `logging.retentionDays` (default 7) is deleted. Set the value to `0` in
//! config to keep logs forever.

use log::LevelFilter;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::{Duration, SystemTime};
use tauri_plugin_log::{Target, TargetKind, TimezoneStrategy};

const DEFAULT_LOG_FILENAME: &str = "sidequest-launcher";
const DEFAULT_RETENTION_DAYS: u32 = 7;

/// CLI options that affect logging. Anything not provided falls back to
/// config / env / default.
#[derive(Debug, Default, Clone)]
pub struct CliOptions {
    pub log_level: Option<String>,
    pub log_file: Option<PathBuf>,
}

/// Parse `--log-level <LEVEL>` / `--log-level=<LEVEL>` and
/// `--log-file <PATH>` / `--log-file=<PATH>` from `std::env::args`.
/// Unknown args are ignored so other tools (Tauri, gtk, …) keep working.
pub fn parse_cli() -> CliOptions {
    let mut opts = CliOptions::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--log-level" => {
                if let Some(v) = args.next() {
                    opts.log_level = Some(v);
                }
            }
            "--log-file" => {
                if let Some(v) = args.next() {
                    opts.log_file = Some(PathBuf::from(v));
                }
            }
            other if other.starts_with("--log-level=") => {
                opts.log_level = Some(other.trim_start_matches("--log-level=").to_string());
            }
            other if other.starts_with("--log-file=") => {
                opts.log_file = Some(PathBuf::from(other.trim_start_matches("--log-file=")));
            }
            _ => {}
        }
    }
    opts
}

pub fn resolve_level(cli: &CliOptions, config_level: &str) -> LevelFilter {
    let raw = cli
        .log_level
        .clone()
        .or_else(|| std::env::var("SIDELAUNCHER_LOG_LEVEL").ok())
        .or_else(|| std::env::var("RUST_LOG").ok())
        .unwrap_or_else(|| config_level.to_string());
    LevelFilter::from_str(raw.trim()).unwrap_or(LevelFilter::Info)
}

pub fn resolve_log_file(
    cli: &CliOptions,
    config_file: Option<&str>,
    app_data_dir: &Path,
) -> PathBuf {
    if let Some(p) = &cli.log_file {
        return p.clone();
    }
    if let Some(p) = config_file {
        let expanded = crate::config::expand_tilde(p);
        return PathBuf::from(expanded);
    }
    app_data_dir.join(format!("{}.log", DEFAULT_LOG_FILENAME))
}

/// Appends a process-startup timestamp (`-YYYYMMDD-HHMMSS`) to the file
/// stem so every launch gets its own log file. Splits the input path into
/// `(directory, base stem)` first so we can hand the directory and the
/// already-timestamped stem to `tauri-plugin-log`'s Folder target.
pub fn timestamp_log_target(log_path: &Path, app_data_dir: &Path) -> (PathBuf, String, String) {
    let (dir, base_stem) = match (log_path.parent(), log_path.file_stem()) {
        (Some(dir), Some(stem)) if !dir.as_os_str().is_empty() => {
            (dir.to_path_buf(), stem.to_string_lossy().into_owned())
        }
        _ => (app_data_dir.to_path_buf(), DEFAULT_LOG_FILENAME.to_string()),
    };
    let ts = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
    let timestamped = format!("{base_stem}-{ts}");
    (dir, timestamped, base_stem)
}

/// Removes log files matching `<base_stem>.log` or `<base_stem>-*.log`
/// (the timestamped variant) whose mtime is older than `retention_days`.
/// `retention_days == 0` is a sentinel for "keep forever" and short-
/// circuits the scan.
///
/// Best-effort: filesystem errors are logged and ignored - a flaky
/// directory shouldn't keep the launcher from starting.
pub fn prune_old_logs(dir: &Path, base_stem: &str, retention_days: u32) {
    if retention_days == 0 {
        return;
    }
    let cutoff = match SystemTime::now()
        .checked_sub(Duration::from_secs(u64::from(retention_days) * 86_400))
    {
        Some(t) => t,
        None => return,
    };
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return,
    };
    let legacy_name = format!("{base_stem}.log");
    let timestamped_prefix = format!("{base_stem}-");
    let mut removed = 0u32;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let matches_legacy = name == legacy_name;
        let matches_timestamped = name.starts_with(&timestamped_prefix) && name.ends_with(".log");
        if !(matches_legacy || matches_timestamped) {
            continue;
        }
        let modified = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        if modified < cutoff {
            match std::fs::remove_file(&path) {
                Ok(()) => removed += 1,
                Err(e) => log::warn!("log retention: failed to remove {}: {}", path.display(), e),
            }
        }
    }
    if removed > 0 {
        log::info!(
            "log retention: removed {removed} log file(s) older than {retention_days} day(s) from {}",
            dir.display()
        );
    }
}

/// Build a configured `tauri-plugin-log` builder. The plugin's `Builder`
/// owns both the stderr sink (so logs show up in `bun run tauri dev` and
/// `journalctl --user`) and the file sink (so cabinet operators can read
/// them after a session). It also installs the `log` crate facade, so
/// existing `log::info!()` calls in the backend keep working unchanged,
/// and exposes the frontend `@tauri-apps/plugin-log` API so SolidJS code
/// can write to the same pipeline.
///
/// The path passed to `TargetKind::Folder` is interpreted as the *directory*
/// containing the log file; the basename comes from the second argument
/// (or `tauri.conf.json`'s `productName` if `None`). We split the resolved
/// `log_path` accordingly so a `logging.file` config override still picks
/// the path the user specified.
pub fn build_plugin(
    cli: &CliOptions,
    config_level: &str,
    config_file: Option<&str>,
    retention_days: Option<u32>,
    app_data_dir: &Path,
) -> tauri_plugin_log::Builder {
    let level = resolve_level(cli, config_level);
    let log_path = resolve_log_file(cli, config_file, app_data_dir);
    let (log_dir, timestamped_stem, base_stem) = timestamp_log_target(&log_path, app_data_dir);
    let _ = std::fs::create_dir_all(&log_dir);

    // Prune BEFORE the plugin opens the new log file so the file we're
    // about to write isn't a candidate for deletion (same-second launches
    // are still safe - the new file's mtime is "now", the cutoff is past).
    prune_old_logs(
        &log_dir,
        &base_stem,
        retention_days.unwrap_or(DEFAULT_RETENTION_DAYS),
    );

    tauri_plugin_log::Builder::new()
        .level(level)
        .timezone_strategy(TimezoneStrategy::UseLocal)
        .format(|out, message, record| {
            out.finish(format_args!(
                "{} [{}] {}: {}",
                chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f"),
                record.level(),
                record.target(),
                message
            ))
        })
        .targets([
            Target::new(TargetKind::Stderr),
            Target::new(TargetKind::Folder {
                path: log_dir,
                file_name: Some(timestamped_stem),
            }),
            // Frontend `log.info(...)` etc. are routed through `Webview`.
            // The plugin pipes them back into the same `log` facade so
            // they hit the stderr + file targets above with a `webview`
            // target label.
            Target::new(TargetKind::Webview),
        ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use serial_test::serial;

    fn clear_env() {
        std::env::remove_var("SIDELAUNCHER_LOG_LEVEL");
        std::env::remove_var("RUST_LOG");
    }

    // ── resolve_level precedence (UNIT-R-20) ────────────────────────────────

    #[test]
    #[serial]
    fn resolve_level_falls_back_to_config_when_nothing_else_set() {
        clear_env();
        let cli = CliOptions::default();
        assert_eq!(resolve_level(&cli, "debug"), LevelFilter::Debug);
    }

    #[test]
    #[serial]
    fn resolve_level_uses_compiled_default_for_invalid_input() {
        clear_env();
        let cli = CliOptions::default();
        // "ridiculous" doesn't parse → falls back to Info.
        assert_eq!(resolve_level(&cli, "ridiculous"), LevelFilter::Info);
    }

    #[test]
    #[serial]
    fn resolve_level_env_overrides_config() {
        clear_env();
        std::env::set_var("RUST_LOG", "trace");
        let cli = CliOptions::default();
        assert_eq!(resolve_level(&cli, "info"), LevelFilter::Trace);
        clear_env();
    }

    #[test]
    #[serial]
    fn resolve_level_sidelauncher_env_overrides_rust_log() {
        clear_env();
        std::env::set_var("RUST_LOG", "trace");
        std::env::set_var("SIDELAUNCHER_LOG_LEVEL", "warn");
        let cli = CliOptions::default();
        assert_eq!(resolve_level(&cli, "info"), LevelFilter::Warn);
        clear_env();
    }

    #[test]
    #[serial]
    fn resolve_level_cli_beats_everything() {
        clear_env();
        std::env::set_var("RUST_LOG", "trace");
        std::env::set_var("SIDELAUNCHER_LOG_LEVEL", "warn");
        let cli = CliOptions {
            log_level: Some("error".into()),
            log_file: None,
        };
        assert_eq!(resolve_level(&cli, "info"), LevelFilter::Error);
        clear_env();
    }

    // ── resolve_log_file precedence ─────────────────────────────────────────

    #[test]
    #[serial]
    fn resolve_log_file_uses_cli_first() {
        std::env::set_var("HOME", "/home/test");
        let cli = CliOptions {
            log_level: None,
            log_file: Some(PathBuf::from("/tmp/cli.log")),
        };
        let p = resolve_log_file(&cli, Some("~/config.log"), Path::new("/var/lib/app"));
        assert_eq!(p, PathBuf::from("/tmp/cli.log"));
    }

    #[test]
    #[serial]
    fn resolve_log_file_expands_tilde_in_config_value() {
        std::env::set_var("HOME", "/home/test");
        let cli = CliOptions::default();
        let p = resolve_log_file(&cli, Some("~/x.log"), Path::new("/var/lib/app"));
        assert_eq!(p, PathBuf::from("/home/test/x.log"));
    }

    #[test]
    #[serial]
    fn resolve_log_file_defaults_to_appdata_when_no_overrides() {
        let cli = CliOptions::default();
        let p = resolve_log_file(&cli, None, Path::new("/var/lib/app"));
        assert_eq!(p, PathBuf::from("/var/lib/app/sidequest-launcher.log"));
    }

    // ── timestamp_log_target ────────────────────────────────────────────────

    #[test]
    fn timestamp_log_target_appends_ymd_hms_to_stem() {
        let (dir, stem, base) = timestamp_log_target(
            &PathBuf::from("/var/lib/app/sidequest-launcher.log"),
            Path::new("/var/lib/app"),
        );
        assert_eq!(dir, PathBuf::from("/var/lib/app"));
        assert_eq!(base, "sidequest-launcher");
        assert!(
            stem.starts_with("sidequest-launcher-")
                && stem.len() == "sidequest-launcher-".len() + "YYYYMMDD-HHMMSS".len(),
            "unexpected timestamped stem: {stem}",
        );
    }

    #[test]
    fn timestamp_log_target_falls_back_to_default_for_empty_path() {
        let (dir, stem, base) = timestamp_log_target(&PathBuf::from(""), Path::new("/var/lib/app"));
        assert_eq!(dir, PathBuf::from("/var/lib/app"));
        assert_eq!(base, "sidequest-launcher");
        assert!(stem.starts_with("sidequest-launcher-"));
    }

    // ── prune_old_logs ──────────────────────────────────────────────────────

    fn touch(path: &Path, contents: &str) {
        std::fs::write(path, contents).unwrap();
    }

    fn set_mtime_days_ago(path: &Path, days: u64) {
        let t = SystemTime::now() - Duration::from_secs(days * 86_400);
        filetime::set_file_mtime(path, filetime::FileTime::from_system_time(t)).unwrap();
    }

    #[test]
    fn prune_old_logs_removes_aged_files_keeps_fresh() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();

        let old_legacy = p.join("sidequest-launcher.log");
        let old_ts = p.join("sidequest-launcher-20240101-000000.log");
        let fresh_ts = p.join("sidequest-launcher-20260520-100000.log");
        let unrelated = p.join("some-other.log");
        touch(&old_legacy, "old");
        touch(&old_ts, "old");
        touch(&fresh_ts, "new");
        touch(&unrelated, "stay");
        set_mtime_days_ago(&old_legacy, 30);
        set_mtime_days_ago(&old_ts, 30);
        set_mtime_days_ago(&fresh_ts, 1);

        prune_old_logs(p, "sidequest-launcher", 7);

        assert!(!old_legacy.exists(), "legacy old file should be removed");
        assert!(!old_ts.exists(), "old timestamped file should be removed");
        assert!(fresh_ts.exists(), "fresh file must survive");
        assert!(unrelated.exists(), "unrelated file must not be touched");
    }

    #[test]
    fn prune_old_logs_retention_zero_is_noop() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();
        let f = p.join("sidequest-launcher-20240101-000000.log");
        touch(&f, "ancient");
        set_mtime_days_ago(&f, 365);
        prune_old_logs(p, "sidequest-launcher", 0);
        assert!(f.exists(), "retention 0 must keep everything");
    }

    #[test]
    fn prune_old_logs_ignores_missing_dir() {
        prune_old_logs(
            Path::new("/nonexistent/path/we/dont/own"),
            "sidequest-launcher",
            7,
        );
    }
}
