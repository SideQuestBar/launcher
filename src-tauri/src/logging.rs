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
//! On every launch the log directory is also scanned and any file the
//! launcher itself wrote (`<stem>-YYYYMMDD-HHMMSS.log`, plus the legacy
//! un-timestamped `<stem>.log`) whose mtime is older than
//! `logging.retentionDays` (default 7) is deleted. Set the value to `0` in
//! config to keep logs forever.

use log::LevelFilter;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};
use tauri_plugin_log::{Target, TargetKind, TimezoneStrategy};

const DEFAULT_LOG_FILENAME: &str = "sidequest-launcher";
const DEFAULT_RETENTION_DAYS: u32 = 7;

/// Where [`build_plugin`] writes the log files: their directory and base stem.
static LOG_LOCATION: OnceLock<(PathBuf, String)> = OnceLock::new();

/// Everything in this module runs *before* `tauri-plugin-log` installs the
/// `log` facade, so `log::warn!()` here would go nowhere. Startup
/// complaints about the logging configuration itself go straight to stderr.
macro_rules! early_warn {
    ($($arg:tt)*) => {
        eprintln!("[sidequest-launcher] logging: {}", format_args!($($arg)*))
    };
}

/// The launcher's CLI options. Anything not provided falls back to
/// config / env / default.
#[derive(Debug, Default, Clone)]
pub struct CliOptions {
    pub log_level: Option<String>,
    pub log_file: Option<PathBuf>,
    /// `--config`: the config file to load instead of the default lookup.
    pub config: Option<PathBuf>,
}

/// Parse `--log-level <LEVEL>`, `--log-file <PATH>` and `--config <PATH>`
/// (each also as `--flag=<VALUE>`) from `std::env::args`.
/// Unknown args are ignored so other tools (Tauri, gtk, …) keep working.
pub fn parse_cli() -> CliOptions {
    parse_args(std::env::args().skip(1))
}

/// Takes the value that follows a flag, but only when it doesn't look like
/// another flag: `--log-level --log-file /x.log` used to swallow
/// `--log-file` as the level and silently drop the file override. The value
/// is only consumed from the iterator when it is accepted.
fn take_flag_value<I: Iterator<Item = String>>(
    args: &mut std::iter::Peekable<I>,
    flag: &str,
) -> Option<String> {
    match args.peek() {
        Some(v) if v.starts_with("--") => {
            early_warn!("{flag} expects a value, found the flag '{v}' - ignoring {flag}");
            None
        }
        Some(_) => args.next(),
        None => {
            early_warn!("{flag} expects a value but none was given - ignoring it");
            None
        }
    }
}

fn parse_args<I: IntoIterator<Item = String>>(args: I) -> CliOptions {
    let mut opts = CliOptions::default();
    let mut args = args.into_iter().peekable();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--log-level" => {
                if let Some(v) = take_flag_value(&mut args, "--log-level") {
                    opts.log_level = Some(v);
                }
            }
            "--log-file" => {
                if let Some(v) = take_flag_value(&mut args, "--log-file") {
                    opts.log_file = Some(PathBuf::from(v));
                }
            }
            "--config" => {
                if let Some(v) = take_flag_value(&mut args, "--config") {
                    opts.config = Some(PathBuf::from(v));
                }
            }
            other if other.starts_with("--config=") => {
                opts.config = Some(PathBuf::from(other.trim_start_matches("--config=")));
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

/// Resolve the effective level from CLI flag → `SIDELAUNCHER_LOG_LEVEL` →
/// `RUST_LOG` → `logging.level` → compiled-in default.
///
/// A source that doesn't parse is skipped with a warning rather than
/// pinning the level to the default: `RUST_LOG=info,hyper=warn` is valid
/// env-filter syntax but not a bare `LevelFilter`, and letting it win used
/// to silently downgrade an explicit `logging.level: debug` to `info`.
pub fn resolve_level(cli: &CliOptions, config_level: &str) -> LevelFilter {
    let overrides = [
        (cli.log_level.clone(), "--log-level"),
        (
            std::env::var("SIDELAUNCHER_LOG_LEVEL").ok(),
            "SIDELAUNCHER_LOG_LEVEL",
        ),
        (std::env::var("RUST_LOG").ok(), "RUST_LOG"),
    ];
    for (value, source) in overrides {
        let Some(raw) = value else { continue };
        match LevelFilter::from_str(raw.trim()) {
            Ok(level) => return level,
            Err(_) => early_warn!(
                "ignoring {source}=\"{raw}\": expected one of off/error/warn/info/debug/trace \
                 (per-module filters are not supported) - falling back to the configured level"
            ),
        }
    }
    LevelFilter::from_str(config_level.trim()).unwrap_or(LevelFilter::Info)
}

/// Resolve a relative log path against the working directory so
/// `--log-file foo.log` writes `./foo.log` instead of silently landing in
/// the app data directory under the default name.
fn absolutise(path: PathBuf) -> PathBuf {
    if path.is_absolute() || path.as_os_str().is_empty() {
        return path;
    }
    match std::env::current_dir() {
        Ok(cwd) => cwd.join(path),
        Err(e) => {
            early_warn!("could not resolve the working directory ({e}); using {path:?} verbatim");
            path
        }
    }
}

pub fn resolve_log_file(
    cli: &CliOptions,
    config_file: Option<&str>,
    app_data_dir: &Path,
) -> PathBuf {
    if let Some(p) = &cli.log_file {
        return absolutise(p.clone());
    }
    if let Some(p) = config_file {
        let expanded = crate::config::expand_tilde(p);
        return absolutise(PathBuf::from(expanded));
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

/// True for the file names this launcher writes, and only those:
/// `<base_stem>-YYYYMMDD-HHMMSS.log` (see [`timestamp_log_target`]) plus
/// the legacy un-timestamped `<base_stem>.log` written by older versions.
///
/// The timestamp shape is matched exactly rather than as `<base_stem>-*`:
/// with `logging.file: ~/backup.log` the loose form made every unrelated
/// `~/backup-<anything>.log` in the user's home a deletion candidate.
fn is_launcher_log_name(name: &str, base_stem: &str) -> bool {
    if name == format!("{base_stem}.log") {
        return true;
    }
    let Some(rest) = name
        .strip_prefix(base_stem)
        .and_then(|r| r.strip_prefix('-'))
        .and_then(|r| r.strip_suffix(".log"))
    else {
        return false;
    };
    // YYYYMMDD-HHMMSS
    rest.len() == 15
        && rest
            .char_indices()
            .all(|(i, c)| if i == 8 { c == '-' } else { c.is_ascii_digit() })
}

/// Whether an entry has aged out. `modified` is `None` when the mtime
/// couldn't be read; such a file is kept, because the previous
/// `unwrap_or(UNIX_EPOCH)` made every unreadable file infinitely old and
/// therefore unconditionally deletable.
fn is_expired(modified: Option<SystemTime>, cutoff: SystemTime) -> bool {
    modified.is_some_and(|m| m < cutoff)
}

/// Removes launcher-written log files (see [`is_launcher_log_name`]) whose
/// mtime is older than `retention_days`. `retention_days == 0` is a
/// sentinel for "keep forever" and short-circuits the scan.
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
    let mut removed = 0u32;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !is_launcher_log_name(name, base_stem) {
            continue;
        }
        let modified = entry.metadata().ok().and_then(|m| m.modified().ok());
        if is_expired(modified, cutoff) {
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

/// The log files this launcher wrote that retention still keeps, the current
/// one included (remote management sends them when an admin asks). Empty
/// before [`build_plugin`] ran.
pub fn log_files() -> Vec<PathBuf> {
    LOG_LOCATION
        .get()
        .map(|(dir, stem)| launcher_logs_in(dir, stem))
        .unwrap_or_default()
}

fn launcher_logs_in(dir: &Path, base_stem: &str) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| is_launcher_log_name(n, base_stem))
        })
        .collect();
    files.sort();
    files
}

/// Build a configured `tauri-plugin-log` builder. The plugin's `Builder`
/// owns both the stderr sink (so logs show up in `bun run tauri dev` and
/// `journalctl --user`) and the file sink (so cabinet operators can read
/// them after a session). It also installs the `log` crate facade, so
/// existing `log::info!()` calls in the backend keep working unchanged,
/// and exposes the frontend `@tauri-apps/plugin-log` API so SolidJS code
/// can write to the same pipeline.
///
/// A third target hands error records to remote management's incident queue
/// (`remote/incidents.rs`); it keeps nothing but a few boot errors when
/// remote management is off.
///
/// `TargetKind::Webview` is deliberately absent: it forwards every backend
/// record *to* the webview as an event (game stdout included), which nothing
/// subscribes to. Frontend records reach the two sinks below without it.
///
/// The path passed to `TargetKind::Folder` is interpreted as the *directory*
/// containing the log file; the basename comes from the second argument
/// (or `tauri.conf.json`'s `productName` if `None`). We split the resolved
/// `log_path` accordingly so a `logging.file` config override still picks
/// the path the user specified.
///
/// A file that can't be written is replaced by the default one, or by none
/// when that can't be written either. The second value says so: something to
/// log as soon as there is a logger.
pub fn build_plugin(
    cli: &CliOptions,
    config_level: &str,
    config_file: Option<&str>,
    retention_days: Option<u32>,
    app_data_dir: &Path,
) -> (tauri_plugin_log::Builder, Option<String>) {
    let level = resolve_level(cli, config_level);
    let wanted = resolve_log_file(cli, config_file, app_data_dir);
    let default = app_data_dir.join(format!("{DEFAULT_LOG_FILENAME}.log"));
    let mut problem = None;
    let target = [wanted, default].iter().find_map(|path| {
        let (dir, stem, base_stem) = timestamp_log_target(path, app_data_dir);
        let file = format!("{stem}.log");
        match check_writable(&dir, &file) {
            Ok(()) => Some((dir, file, base_stem)),
            Err(e) => {
                let file = dir.join(file);
                problem.get_or_insert(format!("cannot write the log {}: {e}", file.display()));
                None
            }
        }
    });

    let mut targets = vec![
        Target::new(TargetKind::Stderr),
        Target::new(TargetKind::Dispatch(crate::remote::incidents::log_target())),
    ];
    if let Some((log_dir, file, base_stem)) = target {
        if let Some(problem) = &mut problem {
            problem.push_str(&format!(" - logging to {} instead", log_dir.display()));
        }
        let _ = LOG_LOCATION.set((log_dir.clone(), base_stem.clone()));

        // Prune BEFORE the plugin opens the new log file so the file we're
        // about to write isn't a candidate for deletion (same-second launches
        // are still safe - the new file's mtime is "now", the cutoff is past).
        prune_old_logs(
            &log_dir,
            &base_stem,
            retention_days.unwrap_or(DEFAULT_RETENTION_DAYS),
        );
        targets.push(Target::new(TargetKind::Folder {
            path: log_dir,
            // With its extension: the plugin replaces what follows the last
            // dot, which would cut the timestamp off `side.quest-<ts>`.
            file_name: Some(file),
        }));
    }

    let builder = tauri_plugin_log::Builder::new()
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
        // The plugin deletes a log that has reached this size and starts it
        // over (its default: 40 000 bytes). As much as remote management
        // sends of one file; a game that prints without end can't fill the
        // disk.
        .max_file_size(u128::from(crate::remote::logs::MAX_FILE_BYTES))
        .targets(targets);
    (builder, problem)
}

/// Whether the plugin will be able to open `dir`/`file`: when it can't, the
/// launcher doesn't start. Tried with a file of its own, since a launch that
/// only wakes up the running launcher must not leave an empty log.
fn check_writable(dir: &Path, file: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let probe = dir.join(format!("{file}.{}", std::process::id()));
    std::fs::File::create(&probe)?;
    std::fs::remove_file(&probe)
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
    fn resolve_level_keeps_config_when_rust_log_uses_module_filters() {
        // Regression: `RUST_LOG=info,hyper=warn` is valid env-filter syntax
        // but not a bare LevelFilter. It used to knock an explicit
        // `logging.level: debug` down to Info.
        clear_env();
        std::env::set_var("RUST_LOG", "info,hyper=warn");
        let cli = CliOptions::default();
        assert_eq!(resolve_level(&cli, "debug"), LevelFilter::Debug);
        clear_env();
    }

    #[test]
    #[serial]
    fn resolve_level_skips_unparseable_source_and_tries_the_next_one() {
        clear_env();
        std::env::set_var("SIDELAUNCHER_LOG_LEVEL", "loud");
        std::env::set_var("RUST_LOG", "trace");
        let cli = CliOptions {
            log_level: Some("verbose".into()),
            log_file: None,
            ..Default::default()
        };
        assert_eq!(resolve_level(&cli, "warn"), LevelFilter::Trace);
        clear_env();
    }

    #[test]
    #[serial]
    fn resolve_level_falls_back_to_default_when_every_source_is_invalid() {
        clear_env();
        std::env::set_var("RUST_LOG", "info,hyper=warn");
        let cli = CliOptions::default();
        assert_eq!(resolve_level(&cli, "ridiculous"), LevelFilter::Info);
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
            ..Default::default()
        };
        assert_eq!(resolve_level(&cli, "info"), LevelFilter::Error);
        clear_env();
    }

    // ── parse_args ──────────────────────────────────────────────────────────

    fn args(list: &[&str]) -> CliOptions {
        parse_args(list.iter().map(|s| s.to_string()))
    }

    #[test]
    fn parse_args_reads_both_flag_forms() {
        let o = args(&["--log-level", "debug", "--log-file", "/tmp/a.log"]);
        assert_eq!(o.log_level.as_deref(), Some("debug"));
        assert_eq!(o.log_file, Some(PathBuf::from("/tmp/a.log")));

        let o = args(&["--log-level=trace", "--log-file=/tmp/b.log"]);
        assert_eq!(o.log_level.as_deref(), Some("trace"));
        assert_eq!(o.log_file, Some(PathBuf::from("/tmp/b.log")));
    }

    #[test]
    fn parse_args_reads_the_config_flag_in_both_forms() {
        let o = args(&["--config", "/etc/launcher/a.yaml"]);
        assert_eq!(o.config, Some(PathBuf::from("/etc/launcher/a.yaml")));

        let o = args(&["--config=b.yaml", "--log-level", "debug"]);
        assert_eq!(o.config, Some(PathBuf::from("b.yaml")));
        assert_eq!(o.log_level.as_deref(), Some("debug"));

        assert_eq!(args(&["--config"]).config, None);
        assert_eq!(args(&["--log-level", "warn"]).config, None);
    }

    #[test]
    fn parse_args_does_not_swallow_a_following_flag_as_a_value() {
        // Regression: `--log-level` used to consume `--log-file`, dropping
        // the file override entirely.
        let o = args(&["--log-level", "--log-file", "/tmp/x.log"]);
        assert_eq!(o.log_level, None);
        assert_eq!(o.log_file, Some(PathBuf::from("/tmp/x.log")));
    }

    #[test]
    fn parse_args_tolerates_a_trailing_flag_without_a_value() {
        let o = args(&["--log-file"]);
        assert_eq!(o.log_file, None);
    }

    #[test]
    fn parse_args_ignores_unknown_arguments() {
        let o = args(&["--gtk-thing", "--log-level", "warn", "positional"]);
        assert_eq!(o.log_level.as_deref(), Some("warn"));
        assert_eq!(o.log_file, None);
    }

    // ── resolve_log_file precedence ─────────────────────────────────────────

    #[test]
    #[serial]
    fn resolve_log_file_uses_cli_first() {
        std::env::set_var("HOME", "/home/test");
        let cli = CliOptions {
            log_level: None,
            log_file: Some(PathBuf::from("/tmp/cli.log")),
            ..Default::default()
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
    fn resolve_log_file_resolves_relative_cli_path_against_cwd() {
        // Regression: a bare `--log-file foo.log` has an empty parent, which
        // used to fall through to `<appDataDir>/sidequest-launcher-<ts>.log`
        // - the chosen name silently discarded.
        let cli = CliOptions {
            log_level: None,
            log_file: Some(PathBuf::from("foo.log")),
            ..Default::default()
        };
        let p = resolve_log_file(&cli, None, Path::new("/var/lib/app"));
        let expected = std::env::current_dir().unwrap().join("foo.log");
        assert_eq!(p, expected);

        let (dir, stem, base) = timestamp_log_target(&p, Path::new("/var/lib/app"));
        assert_eq!(dir, std::env::current_dir().unwrap());
        assert_eq!(base, "foo");
        assert!(stem.starts_with("foo-"), "unexpected stem: {stem}");
    }

    #[test]
    #[serial]
    fn resolve_log_file_resolves_relative_config_path_against_cwd() {
        let cli = CliOptions::default();
        let p = resolve_log_file(&cli, Some("logs/x.log"), Path::new("/var/lib/app"));
        assert_eq!(p, std::env::current_dir().unwrap().join("logs/x.log"));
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

    // ── the log plugin as the launcher sets it up ───────────────────────────

    /// A launcher with this `logging.file` logs these lines. Returns what it
    /// had to say about the file.
    fn log_lines(app_data: &Path, config_file: Option<&str>, lines: &[&str]) -> Option<String> {
        let cli = CliOptions::default();
        let (builder, problem) = build_plugin(&cli, "info", config_file, None, app_data);
        let app = tauri::test::mock_app();
        let (_plugin, _level, logger) = builder.split(app.handle()).expect("the launcher starts");
        for line in lines {
            logger.log(
                &log::Record::builder()
                    .level(log::Level::Info)
                    .target("test")
                    .args(format_args!("{line}"))
                    .build(),
            );
        }
        problem
    }

    /// The one log file in `dir`: its name without the timestamp, its text.
    fn only_log(dir: &Path) -> (String, String) {
        let files: Vec<PathBuf> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.is_file())
            .collect();
        assert_eq!(files.len(), 1, "{files:?}");
        let name = files[0].file_name().unwrap().to_string_lossy().into_owned();
        let stem = name.strip_suffix(".log").unwrap_or(&name);
        let stem = &stem[..stem.len().saturating_sub("-YYYYMMDD-HHMMSS".len())];
        assert!(is_launcher_log_name(&name, stem), "{name}");
        (stem.into(), std::fs::read_to_string(&files[0]).unwrap())
    }

    // Regression: the plugin's default is to delete the log and start over at
    // 40 000 bytes, which a game's output reaches in minutes.
    #[test]
    fn a_long_run_keeps_its_whole_log() {
        let dir = tempfile::tempdir().unwrap();
        // Blank, because the lines go to the test's stderr as well.
        let long = " ".repeat(15_000);
        let problem = log_lines(dir.path(), None, &["the start", &long, &long, &long]);
        assert_eq!(problem, None);
        let (stem, text) = only_log(dir.path());
        assert_eq!(stem, "sidequest-launcher");
        assert!(text.len() > 45_000);
        assert!(text.contains("test: the start"));
    }

    #[test]
    fn a_log_file_name_may_contain_dots() {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join("logs");
        let problem = log_lines(dir.path(), logs.join("side.quest.log").to_str(), &["x"]);
        assert_eq!(problem, None);
        assert_eq!(only_log(&logs).0, "side.quest");
    }

    // Regression: the plugin's error for a file it can't open ends the
    // launcher before it has a window, at every start.
    #[test]
    fn a_log_file_that_cannot_be_written_moves_to_the_app_data_folder() {
        let dir = tempfile::tempdir().unwrap();
        let app_data = dir.path().join("data");
        let file = dir.path().join("file");
        std::fs::write(&file, "").unwrap();
        let too_long = dir.path().join("x".repeat(240));
        for wanted in [file.join("x.log"), too_long] {
            let problem = log_lines(&app_data, wanted.to_str(), &["x"]).unwrap();
            assert!(
                problem.starts_with(&format!(
                    "cannot write the log {}-",
                    wanted.with_extension("").display()
                )),
                "{problem}"
            );
            assert!(
                problem.ends_with(&format!(" - logging to {} instead", app_data.display())),
                "{problem}"
            );
            assert_eq!(only_log(&app_data).0, "sidequest-launcher");
            std::fs::remove_dir_all(&app_data).unwrap();
        }
    }

    #[test]
    fn a_disk_that_cannot_be_written_leaves_the_launcher_without_a_log_file() {
        let dir = tempfile::tempdir().unwrap();
        let app_data = dir.path().join("file");
        std::fs::write(&app_data, "").unwrap();
        let problem = log_lines(&app_data, None, &["x"]).unwrap();
        assert!(problem.starts_with("cannot write the log "), "{problem}");
        assert!(!problem.contains("instead"), "{problem}");
    }

    // A second launch builds the plugin, finds the running launcher and ends.
    #[test]
    fn a_launch_that_never_logs_leaves_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let _ = build_plugin(&CliOptions::default(), "info", None, None, dir.path());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    // ── prune_old_logs ──────────────────────────────────────────────────────

    fn touch(path: &Path, contents: &str) {
        std::fs::write(path, contents).unwrap();
    }

    fn set_mtime_days_ago(path: &Path, days: u64) {
        let t = SystemTime::now() - Duration::from_secs(days * 86_400);
        std::fs::set_times(path, std::fs::FileTimes::new().set_modified(t)).unwrap();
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
    fn prune_old_logs_keeps_user_files_that_merely_share_the_stem() {
        // Regression: `logging.file: ~/backup.log` used to make every aged
        // `~/backup-*.log` in the user's home a deletion candidate.
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();

        let ours = p.join("backup-20240101-000000.log");
        let survivors = [
            p.join("backup-2024.log"),
            p.join("backup-notes.log"),
            p.join("backup-2024010-000000.log"),
            p.join("backup-20240101-00000.log"),
            p.join("backup-20240101-0000000.log"),
            p.join("backup-2024010a-000000.log"),
            p.join("backup-20240101_000000.log"),
            p.join("backup-20240101-000000.log.bak"),
        ];
        touch(&ours, "ours");
        set_mtime_days_ago(&ours, 30);
        for f in &survivors {
            touch(f, "theirs");
            set_mtime_days_ago(f, 365);
        }

        prune_old_logs(p, "backup", 7);

        assert!(!ours.exists(), "our own timestamped rotation should go");
        for f in &survivors {
            assert!(f.exists(), "{} must not be touched", f.display());
        }
    }

    #[test]
    fn is_expired_keeps_entries_with_an_unreadable_mtime() {
        // Regression: a failed metadata()/modified() used to be read as
        // UNIX_EPOCH, i.e. infinitely old, so the file got deleted.
        let cutoff = SystemTime::now() - Duration::from_secs(86_400);
        assert!(!is_expired(None, cutoff));
        assert!(is_expired(Some(SystemTime::UNIX_EPOCH), cutoff));
        assert!(!is_expired(Some(SystemTime::now()), cutoff));
    }

    #[test]
    fn prune_old_logs_ignores_missing_dir() {
        prune_old_logs(
            Path::new("/nonexistent/path/we/dont/own"),
            "sidequest-launcher",
            7,
        );
    }

    #[test]
    fn launcher_logs_in_lists_only_the_launchers_files() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "sidequest-launcher-20261220-101500.log",
            "sidequest-launcher-20261219-090000.log",
            "sidequest-launcher.log",
            "sidequest-launcher-notes.log",
            "other.log",
        ] {
            std::fs::write(dir.path().join(name), "x").unwrap();
        }
        std::fs::create_dir(dir.path().join("sidequest-launcher-20261218-090000.log")).unwrap();
        let names: Vec<String> = launcher_logs_in(dir.path(), "sidequest-launcher")
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            [
                "sidequest-launcher-20261219-090000.log",
                "sidequest-launcher-20261220-101500.log",
                "sidequest-launcher.log",
            ]
        );
        assert!(launcher_logs_in(&dir.path().join("missing"), "x").is_empty());
    }
}
