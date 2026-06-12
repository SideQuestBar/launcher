// SPDX-License-Identifier: GPL-3.0-or-later
//! Auto-update plumbing for SideLauncher.
//!
//! The updater is config-driven: `updater.enabled` toggles the automatic
//! check on launch, and `updater.channel` (`stable` or `prerelease`)
//! picks which manifest URL to follow.
//!
//! - **Stable** channel: `https://github.com/Side-Quest-Bar/launcher/releases/latest/download/latest.json`
//! - GitHub's `releases/latest` alias resolves to the most recent
//!   non-prerelease release, and the release workflow uploads a `latest.json`
//!   manifest alongside the AppImage.
//! - **Prerelease** channel: `https://github.com/Side-Quest-Bar/launcher/releases/download/rolling-prerelease/latest.json`
//! - the pre-release workflow keeps a fixed `rolling-prerelease` release
//!   that's recreated on every push to `master`, so the URL is stable while
//!   the underlying tag rotates.
//!
//! The plugin is registered in both dev and release builds for compile
//! simplicity, but the auto-check is gated on `updater.enabled` - which
//! defaults to `false`. A dev build with the default placeholder public
//! key would refuse to install anything anyway, so leaving the plugin
//! mounted is harmless.

use crate::config::{UpdateChannel, UpdaterConfig};

pub const STABLE_ENDPOINT: &str =
    "https://github.com/Side-Quest-Bar/launcher/releases/latest/download/latest.json";
pub const PRERELEASE_ENDPOINT: &str =
    "https://github.com/Side-Quest-Bar/launcher/releases/download/rolling-prerelease/latest.json";

/// Returns the manifest URL for the configured channel.
pub fn endpoint_for(channel: UpdateChannel) -> &'static str {
    match channel {
        UpdateChannel::Stable => STABLE_ENDPOINT,
        UpdateChannel::Prerelease => PRERELEASE_ENDPOINT,
    }
}

/// Background helper that waits `check_delay_secs` after launcher boot and
/// then asks the updater plugin to look for a new version. Only runs when
/// `updater.enabled` is true. Errors are logged but never panic - auto-update
/// is best-effort and must never break the launcher boot path.
///
/// Present in both dev and release builds; the only gate is the
/// `updater.enabled` config flag (see the module doc).
pub fn spawn_auto_check(app: tauri::AppHandle, cfg: UpdaterConfig) {
    use tauri_plugin_updater::UpdaterExt;

    if !cfg.enabled {
        log::info!("updater: auto-check disabled in config (updater.enabled = false)");
        return;
    }
    let endpoint = endpoint_for(cfg.channel);
    let delay = std::time::Duration::from_secs(cfg.check_delay_secs as u64);
    log::info!(
        "updater: auto-check enabled, channel={:?}, endpoint={}, delay={}s",
        cfg.channel,
        endpoint,
        cfg.check_delay_secs
    );

    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(delay).await;
        let endpoint_url = match url::Url::parse(endpoint) {
            Ok(u) => u,
            Err(e) => {
                log::error!("updater: invalid endpoint URL {}: {}", endpoint, e);
                return;
            }
        };
        let builder = match app.updater_builder().endpoints(vec![endpoint_url]) {
            Ok(b) => b,
            Err(e) => {
                log::error!("updater: failed to set endpoint: {}", e);
                return;
            }
        };
        let updater = match builder.build() {
            Ok(u) => u,
            Err(e) => {
                log::error!("updater: failed to build updater: {}", e);
                return;
            }
        };
        match updater.check().await {
            Ok(Some(update)) => {
                log::info!(
                    "updater: update available ({} → {}), downloading…",
                    update.current_version,
                    update.version
                );
                // The progress callback is `Fn` (callable from multiple
                // chunks without borrowing exclusively), so the running
                // byte total has to live in an atomic instead of a plain
                // local. Cheap on the hot path - debug level only logs
                // when the level filter allows it.
                let downloaded = std::sync::atomic::AtomicU64::new(0);
                if let Err(e) = update
                    .download_and_install(
                        |chunk_len, content_length| {
                            let total_so_far = downloaded
                                .fetch_add(chunk_len as u64, std::sync::atomic::Ordering::Relaxed)
                                + chunk_len as u64;
                            if let Some(total) = content_length {
                                log::debug!("updater: {} / {} bytes", total_so_far, total);
                            }
                        },
                        || log::info!("updater: download complete, applying"),
                    )
                    .await
                {
                    log::error!("updater: download_and_install failed: {}", e);
                    return;
                }
                log::info!("updater: update applied - relaunching");
                app.restart();
            }
            Ok(None) => log::info!("updater: no update available"),
            Err(e) => log::warn!("updater: check failed: {}", e),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_for_stable_points_at_latest_alias() {
        assert!(endpoint_for(UpdateChannel::Stable).contains("releases/latest/download"));
    }

    #[test]
    fn endpoint_for_prerelease_points_at_rolling_tag() {
        assert!(endpoint_for(UpdateChannel::Prerelease).contains("rolling-prerelease"));
    }

    #[test]
    fn endpoints_target_the_canonical_repo() {
        assert!(STABLE_ENDPOINT.contains("Side-Quest-Bar/launcher"));
        assert!(PRERELEASE_ENDPOINT.contains("Side-Quest-Bar/launcher"));
    }
}
