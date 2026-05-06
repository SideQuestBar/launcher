//! Logging setup for the launcher.
//!
//! The launcher logs simultaneously to stderr (so logs show up in
//! `bun run tauri dev` and `journalctl --user`) and to a file under the app
//! data directory so cabinet operators can read them after a session.
//!
//! Level resolution order (highest priority first):
//!   1. `--log-level <LEVEL>` CLI flag
//!   2. `SIDELAUNCHER_LOG_LEVEL` environment variable
//!   3. `RUST_LOG` environment variable
//!   4. `logging.level` field in `config.yaml`
//!   5. compiled-in default (`info`)
//!
//! The log file lives at `<appDataDir>/sidequest-launcher.log` by default and
//! can be overridden with `logging.file` in `config.yaml`.

use log::LevelFilter;
use std::path::{Path, PathBuf};
use std::str::FromStr;

const DEFAULT_LOG_FILENAME: &str = "sidequest-launcher.log";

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
                opts.log_file =
                    Some(PathBuf::from(other.trim_start_matches("--log-file=")));
            }
            _ => {}
        }
    }
    opts
}

fn resolve_level(cli: &CliOptions, config_level: &str) -> LevelFilter {
    let raw = cli
        .log_level
        .clone()
        .or_else(|| std::env::var("SIDELAUNCHER_LOG_LEVEL").ok())
        .or_else(|| std::env::var("RUST_LOG").ok())
        .unwrap_or_else(|| config_level.to_string());
    LevelFilter::from_str(raw.trim()).unwrap_or(LevelFilter::Info)
}

fn resolve_log_file(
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
    app_data_dir.join(DEFAULT_LOG_FILENAME)
}

/// Initialise logging. Safe to call exactly once. Subsequent calls log a
/// warning and are no-ops.
pub fn init(
    cli: &CliOptions,
    config_level: &str,
    config_file: Option<&str>,
    app_data_dir: &Path,
) {
    let level = resolve_level(cli, config_level);
    let log_path = resolve_log_file(cli, config_file, app_data_dir);

    if let Some(parent) = log_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }

    let mut dispatch = fern::Dispatch::new()
        .format(|out, message, record| {
            out.finish(format_args!(
                "{} [{}] {}: {}",
                chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f"),
                record.level(),
                record.target(),
                message
            ))
        })
        .level(level)
        .chain(std::io::stderr());

    match fern::log_file(&log_path) {
        Ok(file) => {
            dispatch = dispatch.chain(file);
        }
        Err(e) => {
            eprintln!(
                "Failed to open log file {}: {} — falling back to stderr only.",
                log_path.display(),
                e
            );
        }
    }

    if let Err(e) = dispatch.apply() {
        eprintln!("Logger already initialised: {}", e);
        return;
    }

    log::info!(
        "Logging initialised at level {} (file: {})",
        level,
        log_path.display()
    );
}
