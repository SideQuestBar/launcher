// SPDX-License-Identifier: GPL-3.0-or-later
//! The station's `config.yaml`, edited on the platform.
//!
//! The platform keeps a config per station (`GET /config`). On every sync the
//! launcher compares its revision with the one it last wrote and, when they
//! differ, merges it into `config.yaml`; the file is read at the next launcher
//! start like any hand-edited one. The launcher tells the platform what it
//! runs with and which revision is on disk (`config` in the status report), so
//! the platform can show "restart to apply".
//!
//! What the platform can never change: `remote.enabled`, `remote.url` and
//! `remote.token` (the link this very feature runs over - a typo there could
//! not be fixed from the platform any more) and `categories` (already replaced
//! by the deployment's). For the same reason a config with a `remote.caCert`
//! this station can't load is refused. A section the platform doesn't send is
//! left alone.

use super::client::StationClient;
use super::model::{fsync_dir, read_json, write_json_atomic};
use crate::config::{LauncherConfig, SystemUpdatesConfig};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use serde_norway::{Mapping, Value as Yaml};
use std::path::{Path, PathBuf};

/// Top-level sections taken from the platform as a whole.
const MANAGED_SECTIONS: [&str; 8] = [
    "mqtt",
    "runners",
    "ui",
    "logging",
    "controller",
    "updater",
    "autostart",
    LIVE_SECTION,
];
/// The section that needs no launcher restart: a changed schedule reaches
/// [`crate::system_updates`] right away.
const LIVE_SECTION: &str = "systemUpdates";
/// `remote.*` keys that stay whatever the local file says.
const LOCAL_REMOTE_KEYS: [&str; 3] = ["enabled", "url", "token"];
/// `(section, setting)` that stay as the local file has them when the platform
/// doesn't send them. It never holds a password it wasn't given, and a config
/// saved there before it knew `softwareRendering` would leave the machines that
/// need it with a blank window.
const KEPT_UNLESS_SENT: [(&str, &str); 2] = [("mqtt", "password"), ("ui", "softwareRendering")];

const HEADER: &str =
    "# Managed from the SideQuest platform: the station's Config tab writes this\n\
                      # file. Changes made here to anything but `categories` and remote.enabled /\n\
                      # remote.url / remote.token are replaced the next time it is saved there.\n";

/// `GET /config` response.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ManagedConfig {
    pub revision: String,
    pub config: Map<String, Value>,
}

/// `<appdata>/remote/config.json`: the revision last written to `config.yaml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Written {
    revision: String,
}

/// `config` in the status report.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigStatus {
    /// What this launcher process runs with, defaults filled in, without
    /// secrets and without the parts the platform doesn't manage.
    pub running: Value,
    /// The platform revision `config.yaml` holds. Differs from
    /// `running_revision` until the launcher restarts.
    pub revision: Option<String>,
    /// The platform revision this process loaded at start.
    pub running_revision: Option<String>,
    /// Why the platform's config could not be written, if it couldn't.
    pub error: Option<String>,
}

/// The loaded config as the platform's editor shows it.
pub fn running_config(cfg: &LauncherConfig) -> Value {
    let mut value = serde_json::to_value(cfg).unwrap_or(Value::Null);
    if let Some(root) = value.as_object_mut() {
        root.remove("categories");
        if let Some(remote) = root.get_mut("remote").and_then(Value::as_object_mut) {
            for key in LOCAL_REMOTE_KEYS {
                remote.remove(key);
            }
        }
        if let Some(mqtt) = root.get_mut("mqtt").and_then(Value::as_object_mut) {
            mqtt.remove("password");
        }
    }
    value
}

fn yaml(value: &Value) -> Result<Yaml, String> {
    serde_norway::to_value(value).map_err(|e| format!("cannot convert the config: {e}"))
}

fn key(name: &str) -> Yaml {
    Yaml::String(name.to_string())
}

/// `local` (the parsed `config.yaml`) with the platform's sections put in.
/// Fails when the result is not a config the launcher can load.
pub fn merge(local: Yaml, managed: &Map<String, Value>) -> Result<Mapping, String> {
    let mut root = match local {
        Yaml::Mapping(m) => m,
        Yaml::Null => Mapping::new(),
        _ => return Err("config.yaml is not a mapping".into()),
    };

    for section in MANAGED_SECTIONS {
        match managed.get(section) {
            None => {}
            Some(Value::Null) => {
                root.remove(key(section));
            }
            Some(value) => {
                let mut new = yaml(value)?;
                for (_, name) in KEPT_UNLESS_SENT.iter().filter(|(s, _)| *s == section) {
                    if value.get(name).is_some() {
                        continue;
                    }
                    let kept = root
                        .get(key(section))
                        .and_then(|m| m.get(*name))
                        .filter(|v| !v.is_null())
                        .cloned();
                    if let (Some(kept), Yaml::Mapping(m)) = (kept, &mut new) {
                        m.insert(key(name), kept);
                    }
                }
                root.insert(key(section), new);
            }
        }
    }

    if let Some(remote) = managed.get("remote").and_then(Value::as_object) {
        let mut local_remote = match root.remove(key("remote")) {
            Some(Yaml::Mapping(m)) => m,
            _ => Mapping::new(),
        };
        for (name, value) in remote {
            if LOCAL_REMOTE_KEYS.contains(&name.as_str()) {
                continue;
            }
            if value.is_null() {
                local_remote.remove(key(name));
            } else {
                local_remote.insert(key(name), yaml(value)?);
            }
        }
        root.insert(key("remote"), Yaml::Mapping(local_remote));
    }

    let cfg = serde_norway::from_value::<LauncherConfig>(Yaml::Mapping(root.clone()))
        .map_err(|e| format!("the platform's config is not valid for this launcher: {e}"))?;
    // With a certificate that can't be loaded the next start would have no
    // connection, and nobody could correct it from the platform.
    if managed
        .get("remote")
        .is_some_and(|r| r.get("caCert").is_some())
    {
        StationClient::new(&cfg.remote)
            .map_err(|e| format!("remote.caCert can't be used on this station: {e}"))?;
    }
    Ok(root)
}

/// Temp file (0600: the config holds the station token) + fsync + rename.
fn write_config(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let tmp = parent.join(format!(".config.yaml.{}.tmp", std::process::id()));
    {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    fsync_dir(parent);
    Ok(())
}

/// Merges `managed` into the file at `config_path`. Returns whether the file
/// changed. The previous file is kept next to it as `config.yaml.bak`.
pub fn apply(config_path: &Path, managed: &Map<String, Value>) -> Result<bool, String> {
    let io = |e: std::io::Error| format!("{}: {e}", config_path.display());
    let text = std::fs::read_to_string(config_path).map_err(io)?;
    let local: Yaml = serde_norway::from_str(&text)
        .map_err(|e| format!("cannot parse {}: {e}", config_path.display()))?;
    let merged = merge(local.clone(), managed)?;
    if Yaml::Mapping(merged.clone()) == local {
        return Ok(false);
    }
    let body = serde_norway::to_string(&merged)
        .map_err(|e| format!("cannot serialise the config: {e}"))?;
    let backup = config_path.with_extension("yaml.bak");
    write_config(&backup, &text).map_err(|e| format!("{}: {e}", backup.display()))?;
    write_config(config_path, &format!("{HEADER}{body}")).map_err(io)?;
    Ok(true)
}

/// Keeps `config.yaml` in step with the platform and knows what to report.
pub struct ConfigSync {
    config_path: PathBuf,
    state_path: PathBuf,
    status: ConfigStatus,
}

impl ConfigSync {
    /// `state_path`: `<appdata>/remote/config.json`. Called at boot, so the
    /// revision on disk is the one this process loaded.
    pub fn new(config_path: &Path, state_path: PathBuf, cfg: &LauncherConfig) -> Self {
        let revision = match read_json::<Written>(&state_path) {
            Ok(written) => written.map(|w| w.revision),
            Err(e) => {
                log::warn!("remote: {e} - the platform's config will be written again");
                None
            }
        };
        Self {
            config_path: config_path.to_path_buf(),
            state_path,
            status: ConfigStatus {
                running: running_config(cfg),
                running_revision: revision.clone(),
                revision,
                error: None,
            },
        }
    }

    pub fn status(&self) -> &ConfigStatus {
        &self.status
    }

    /// What a sync fetched: `None` when the platform doesn't manage this
    /// station's config. Writes it when its revision isn't on disk yet, and
    /// then returns the section that takes effect right away.
    pub fn offer(&mut self, managed: Option<&ManagedConfig>) -> Option<SystemUpdatesConfig> {
        let Some(managed) = managed else {
            self.status.error = None;
            return None;
        };
        if self.status.revision.as_deref() == Some(managed.revision.as_str()) {
            self.status.error = None;
            return None;
        }
        let written = apply(&self.config_path, &managed.config).and_then(|changed| {
            let state = Written {
                revision: managed.revision.clone(),
            };
            write_json_atomic(&self.state_path, &state)
                .map_err(|e| format!("{}: {e}", self.state_path.display()))?;
            Ok(changed)
        });
        match written {
            Ok(changed) => {
                self.status.revision = Some(managed.revision.clone());
                self.status.error = None;
                let live = self.take_live_section(&managed.revision);
                log::info!(
                    "remote: config revision {} {}{}",
                    managed.revision,
                    if changed {
                        "written to config.yaml"
                    } else {
                        "matches config.yaml"
                    },
                    if self.status.running_revision == self.status.revision {
                        ""
                    } else {
                        " - it takes effect at the next launcher start"
                    }
                );
                live
            }
            Err(e) => {
                log::warn!("remote: the platform's config was not applied: {e}");
                self.status.error = Some(e);
                None
            }
        }
    }

    /// The file was just written: what of it runs from now on. When nothing
    /// else differs from what this process loaded, no restart is needed.
    fn take_live_section(&mut self, revision: &str) -> Option<SystemUpdatesConfig> {
        let text = std::fs::read_to_string(&self.config_path).ok()?;
        let written: LauncherConfig = serde_norway::from_str(&text).ok()?;
        let on_disk = running_config(&written);
        self.status.running[LIVE_SECTION] = on_disk[LIVE_SECTION].clone();
        if self.status.running == on_disk {
            self.status.running_revision = Some(revision.to_string());
        }
        Some(written.system_updates)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tempfile::TempDir;

    const LOCAL: &str = r#"
# a comment
categories:
  - label: Arcade
    games: [celeste]
mqtt:
  host: 10.0.0.2
  password: hunter2
ui:
  language: de
  showClock: true
controller:
  deadzone: 0.3
remote:
  enabled: true
  url: https://launcher.example.com
  token: sls_secret
  syncIntervalMins: 15
"#;

    fn managed(value: Value) -> Map<String, Value> {
        value.as_object().expect("object").clone()
    }

    fn merged(value: Value) -> LauncherConfig {
        let root = merge(serde_norway::from_str(LOCAL).unwrap(), &managed(value)).unwrap();
        serde_norway::from_value(Yaml::Mapping(root)).unwrap()
    }

    #[test]
    fn managed_sections_replace_the_local_ones() {
        let cfg = merged(json!({
            "ui": { "language": "fr", "uiScale": 1.2 },
            "updater": { "enabled": true, "channel": "prerelease" },
        }));
        assert_eq!(cfg.ui.language, "fr");
        // Replaced as a whole: what the platform left out is back to default.
        assert!(!cfg.ui.show_clock);
        assert!(cfg.updater.enabled);
        // A section the platform didn't send is untouched.
        assert_eq!(cfg.controller.deadzone, 0.3);
        assert_eq!(cfg.categories[0].games, ["celeste"]);
    }

    #[test]
    fn the_link_to_the_platform_cannot_be_changed_from_the_platform() {
        let cfg = merged(json!({
            "remote": {
                "enabled": false,
                "url": "https://evil.example",
                "token": "other",
                "syncIntervalMins": 5,
                "player": { "enabled": true, "idleSignOutSecs": 60 },
            },
        }));
        assert!(cfg.remote.enabled);
        assert_eq!(cfg.remote.url, "https://launcher.example.com");
        assert_eq!(cfg.remote.token, "sls_secret");
        assert_eq!(cfg.remote.sync_interval_mins, 5);
        assert!(cfg.remote.player.enabled);
        assert_eq!(cfg.remote.player.idle_sign_out_secs, 60);
    }

    const CA: &str = "-----BEGIN CERTIFICATE-----\n\
MIIBWzCCAQCgAwIBAgIUQiO/fri6mDZv2zV7mnjFjXbWKbYwCgYIKoZIzj0EAwIw\n\
EjEQMA4GA1UEAwwHVGVzdCBDQTAgFw0yNjEyMjMxODM4MTFaGA8yMTI2MTEyOTE4\n\
MzgxMVowEjEQMA4GA1UEAwwHVGVzdCBDQTBZMBMGByqGSM49AgEGCCqGSM49AwEH\n\
A0IABOWwKBWhD3soFP7okmC7cTybamXPAONf1I9Q2V3PlwgQg7TCsPtePIilZH3D\n\
8zuZ20H57hrvf80Q0AUtSqgSEsGjMjAwMB0GA1UdDgQWBBSNTOs0tqR4ogV9FC/u\n\
SuaISZxFKzAPBgNVHRMBAf8EBTADAQH/MAoGCCqGSM49BAMCA0kAMEYCIQCaMmvj\n\
Ih5TUd13MCGpDT4CRdhSp1DkHq/3pQ0qrX6E4gIhAI76pgobrYi+pqyHcy0AQRmi\n\
0/bOwMvdy97VUgM6TMIb\n\
-----END CERTIFICATE-----\n";

    // The next start would have no connection left to correct it over.
    #[test]
    fn a_ca_certificate_that_cannot_be_loaded_is_refused() {
        let dir = TempDir::new().unwrap();
        let file = |name: &str, text: &str| {
            let path = dir.path().join(name);
            std::fs::write(&path, text).unwrap();
            path.display().to_string()
        };
        let with = |ca: Value| {
            let local = LOCAL.replace("  syncIntervalMins: 15", "  caCert: /old/ca.pem");
            merge(
                serde_norway::from_str(&local).unwrap(),
                &managed(json!({ "remote": { "caCert": ca } })),
            )
            .map(|root| serde_norway::from_value::<LauncherConfig>(Yaml::Mapping(root)).unwrap())
        };
        let nonsense = CA.replace("MIIB", "AAAA");
        for bad in [
            dir.path().join("missing.pem").display().to_string(),
            file("notes.pem", "not a certificate"),
            file("nonsense.pem", &nonsense),
        ] {
            let err = with(json!(bad)).unwrap_err();
            assert!(err.contains("remote.caCert"), "{bad}: {err}");
        }

        let good = file("ca.pem", CA);
        assert_eq!(with(json!(good)).unwrap().remote.ca_cert, Some(good));
        assert_eq!(with(Value::Null).unwrap().remote.ca_cert, None);
        // Not the platform's mistake, so everything else still arrives.
        let local = LOCAL.replace("  syncIntervalMins: 15", "  caCert: /old/ca.pem");
        let kept = merge(
            serde_norway::from_str(&local).unwrap(),
            &managed(json!({ "remote": { "syncIntervalMins": 5 } })),
        );
        assert!(kept.is_ok());
    }

    #[test]
    fn the_mqtt_password_stays_unless_the_platform_sets_one() {
        let kept = merged(json!({ "mqtt": { "host": "10.0.0.9", "port": 8883 } }));
        let mqtt = kept.mqtt.expect("mqtt");
        assert_eq!(mqtt.host, "10.0.0.9");
        assert_eq!(mqtt.password.as_deref(), Some("hunter2"));

        let set = merged(json!({ "mqtt": { "host": "10.0.0.9", "password": "new" } }));
        assert_eq!(set.mqtt.expect("mqtt").password.as_deref(), Some("new"));
    }

    #[test]
    fn software_rendering_stays_unless_the_platform_sets_it() {
        let local = "ui:\n  softwareRendering: true\n  showClock: true\n";
        let merged = |value: Value| -> LauncherConfig {
            let root = merge(serde_norway::from_str(local).unwrap(), &managed(value)).unwrap();
            serde_norway::from_value(Yaml::Mapping(root)).unwrap()
        };
        // Saved on the platform before it knew the setting.
        let kept = merged(json!({ "ui": { "language": "fr" } }));
        assert_eq!(kept.ui.language, "fr");
        assert!(kept.ui.software_rendering);
        assert!(!kept.ui.show_clock);

        let set = merged(json!({ "ui": { "softwareRendering": false } }));
        assert!(!set.ui.software_rendering);
    }

    #[test]
    fn a_null_section_is_removed() {
        assert!(merged(json!({ "mqtt": null })).mqtt.is_none());
    }

    #[test]
    fn a_config_the_launcher_cannot_load_is_refused() {
        let local: Yaml = serde_norway::from_str(LOCAL).unwrap();
        let err = merge(local, &managed(json!({ "ui": { "uiScale": "huge" } }))).unwrap_err();
        assert!(err.contains("not valid"), "{err}");
    }

    #[test]
    fn running_config_leaves_out_secrets_and_unmanaged_parts() {
        let cfg: LauncherConfig = serde_norway::from_str(LOCAL).unwrap();
        let running = running_config(&cfg);
        assert_eq!(running["ui"]["language"], "de");
        assert_eq!(running["mqtt"]["host"], "10.0.0.2");
        assert_eq!(running["mqtt"]["topic_prefix"], "gamestation");
        assert_eq!(running["remote"]["syncIntervalMins"], 15);
        assert_eq!(running["remote"]["player"]["enabled"], false);
        let text = running.to_string();
        assert!(!text.contains("hunter2"), "{text}");
        assert!(!text.contains("sls_secret"), "{text}");
        assert!(running.get("categories").is_none());
        assert!(running["remote"].get("url").is_none());
        assert!(running["remote"].get("enabled").is_none());
    }

    fn station(dir: &TempDir) -> (PathBuf, PathBuf, LauncherConfig) {
        let config = dir.path().join("config.yaml");
        std::fs::write(&config, LOCAL).unwrap();
        let cfg = serde_norway::from_str(LOCAL).unwrap();
        (config, dir.path().join("remote/config.json"), cfg)
    }

    #[test]
    fn a_new_revision_is_written_once_and_reported_as_pending() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new().unwrap();
        let (config, state, cfg) = station(&dir);
        let mut sync = ConfigSync::new(&config, state.clone(), &cfg);
        assert_eq!(sync.status().revision, None);

        let offer = ManagedConfig {
            revision: "r1".into(),
            config: managed(json!({ "ui": { "language": "fr" } })),
        };
        sync.offer(Some(&offer));
        assert_eq!(sync.status().revision.as_deref(), Some("r1"));
        assert_eq!(sync.status().running_revision, None);
        assert_eq!(sync.status().error, None);
        // Still what this process runs with.
        assert_eq!(sync.status().running["ui"]["language"], "de");

        let text = std::fs::read_to_string(&config).unwrap();
        let written: LauncherConfig = serde_norway::from_str(&text).unwrap();
        assert_eq!(written.ui.language, "fr");
        assert_eq!(written.remote.token, "sls_secret");
        assert!(text.starts_with("# Managed from the SideQuest platform"));
        let mode = std::fs::metadata(&config).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(
            std::fs::read_to_string(dir.path().join("config.yaml.bak")).unwrap(),
            LOCAL
        );

        // The same revision again doesn't touch a file edited since.
        std::fs::write(&config, LOCAL).unwrap();
        sync.offer(Some(&offer));
        assert_eq!(std::fs::read_to_string(&config).unwrap(), LOCAL);

        // After a restart that revision is the running one.
        let restarted = ConfigSync::new(&config, state, &written);
        assert_eq!(restarted.status().running_revision.as_deref(), Some("r1"));
        assert_eq!(restarted.status().running["ui"]["language"], "fr");
    }

    #[test]
    fn a_changed_update_schedule_needs_no_restart() {
        let dir = TempDir::new().unwrap();
        let (config, state, cfg) = station(&dir);
        let mut sync = ConfigSync::new(&config, state, &cfg);
        let offer = |revision: &str, value: Value| ManagedConfig {
            revision: revision.into(),
            config: managed(value),
        };
        let schedule = json!({ "mode": "auto", "days": ["mon"], "from": "02:30", "to": "05:00" });
        let live = sync
            .offer(Some(&offer("r1", json!({ "systemUpdates": schedule }))))
            .expect("live section");
        assert_eq!(live.mode, crate::config::SystemUpdateMode::Auto);
        assert_eq!(live.days, [crate::config::Day::Mon]);
        assert_eq!(sync.status().running_revision.as_deref(), Some("r1"));
        assert_eq!(sync.status().running["systemUpdates"]["from"], "02:30");

        // Together with something that does need one.
        let both = json!({ "systemUpdates": { "mode": "notify" }, "ui": { "language": "fr" } });
        let live = sync.offer(Some(&offer("r2", both))).expect("live section");
        assert_eq!(live.mode, crate::config::SystemUpdateMode::Notify);
        assert_eq!(sync.status().revision.as_deref(), Some("r2"));
        assert_eq!(sync.status().running_revision.as_deref(), Some("r1"));
        assert_eq!(sync.status().running["systemUpdates"]["mode"], "notify");
        assert_eq!(sync.status().running["ui"]["language"], "de");
    }

    #[test]
    fn an_invalid_config_leaves_the_file_alone_and_is_reported() {
        let dir = TempDir::new().unwrap();
        let (config, state, cfg) = station(&dir);
        let mut sync = ConfigSync::new(&config, state, &cfg);
        sync.offer(Some(&ManagedConfig {
            revision: "bad".into(),
            config: managed(json!({ "ui": { "launchDelaySecs": -1 } })),
        }));
        assert_eq!(sync.status().revision, None);
        assert!(sync
            .status()
            .error
            .as_deref()
            .unwrap()
            .contains("not valid"));
        assert_eq!(std::fs::read_to_string(&config).unwrap(), LOCAL);
        assert!(!dir.path().join("config.yaml.bak").exists());

        // An unmanaged station has nothing to complain about.
        sync.offer(None);
        assert_eq!(sync.status().error, None);
    }

    /// A config exactly as the platform's Config tab saves it (every section,
    /// its key names): the launcher must be able to load the merge.
    const FROM_PLATFORM: &str = r#"{
  "revision": "ccc542f275b5be47",
  "config": {
    "mqtt": {
      "host": "10.0.0.2",
      "port": 1883,
      "password": "hunter2",
      "machine_id": "cab-verify",
      "topic_prefix": "gamestation",
      "qos": 1,
      "discovery": false,
      "discovery_prefix": "homeassistant",
      "allow_system_actions": true
    },
    "runners": {
      "proton": {
        "steamRoot": "~/.steam/root",
        "version": "Proton - Experimental",
        "prefixRoot": "~/.proton"
      },
      "pcsx2": {
        "appImage": "pcsx2-qt",
        "defaultArgs": [
          "-bigpicture",
          "-fullscreen"
        ],
        "settingsIni": "~/.config/PCSX2/inis/PCSX2.ini"
      },
      "duckstation": {
        "appImage": "duckstation-qt",
        "defaultArgs": [
          "-batch",
          "-fullscreen"
        ],
        "settingsIni": "~/.local/share/duckstation/settings.ini"
      }
    },
    "ui": {
      "language": "fr",
      "allowVolumeControl": true,
      "allowRestart": true,
      "allowRestartLauncher": true,
      "allowShutdown": true,
      "enableProfiles": false,
      "showClock": true,
      "timeFormat": "24h",
      "uiScale": 1,
      "launchDelaySecs": 5,
      "enablePlaytimeTracking": false,
      "softwareRendering": false,
      "idleMode": {
        "idleTimeoutSecs": 0,
        "startDelaySecs": 0,
        "slideDurationSecs": 30,
        "bottomLabel": "",
        "autoCloseCountdownSecs": 120,
        "postLaunchGraceSecs": 300
      },
      "inGameMenu": {
        "showSettings": true,
        "showHelp": true,
        "showAboutGame": true
      },
      "notch": {
        "text": "SideQuest"
      }
    },
    "logging": {
      "level": "info",
      "retentionDays": 7
    },
    "controller": {
      "deadzone": 0.2,
      "vibration": true
    },
    "updater": {
      "enabled": false,
      "channel": "stable",
      "checkDelaySecs": 30
    },
    "systemUpdates": {
      "mode": "auto",
      "days": ["mon", "tue"],
      "from": "04:00",
      "to": "07:00",
      "checkIntervalHours": 6
    },
    "autostart": {
      "enabled": false,
      "args": []
    },
    "remote": {
      "syncIntervalMins": 15,
      "metricsIntervalSecs": 30,
      "player": {
        "enabled": true,
        "idleSignOutSecs": 300,
        "screenshotCommand": [
          "spectacle",
          "--background",
          "--nonotify",
          "--fullscreen",
          "--output",
          "{file}"
        ],
        "shareButton": true,
        "cloudSaves": true
      }
    }
  }
}"#;

    #[test]
    fn a_config_saved_on_the_platform_loads() {
        let managed: ManagedConfig = serde_json::from_str(FROM_PLATFORM).unwrap();
        let root = merge(serde_norway::from_str(LOCAL).unwrap(), &managed.config).unwrap();
        let cfg: LauncherConfig = serde_norway::from_value(Yaml::Mapping(root)).unwrap();
        assert_eq!(cfg.ui.language, "fr");
        assert_eq!(
            cfg.ui.notch.and_then(|n| n.text).as_deref(),
            Some("SideQuest")
        );
        let mqtt = cfg.mqtt.expect("mqtt");
        assert_eq!(mqtt.machine_id.as_deref(), Some("cab-verify"));
        assert!(mqtt.allow_system_actions);
        assert_eq!(mqtt.password.as_deref(), Some("hunter2"));
        assert_eq!(
            cfg.runners.pcsx2.default_args,
            ["-bigpicture", "-fullscreen"]
        );
        assert!(cfg.remote.player.enabled);
        assert_eq!(cfg.remote.player.screenshot_command[0], "spectacle");
        assert_eq!(cfg.remote.token, "sls_secret");
        assert_eq!(cfg.categories.len(), 1);
        assert_eq!(
            cfg.system_updates.mode,
            crate::config::SystemUpdateMode::Auto
        );
        assert_eq!(cfg.system_updates.days.len(), 2);
    }

    #[test]
    fn managed_config_parses_the_protocol_example() {
        let managed: ManagedConfig = serde_json::from_str(
            r#"{ "revision": "9f2c", "config": { "ui": { "language": "en" }, "mqtt": null } }"#,
        )
        .unwrap();
        assert_eq!(managed.revision, "9f2c");
        assert!(managed.config["mqtt"].is_null());
    }
}
