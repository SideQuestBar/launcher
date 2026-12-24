// SPDX-License-Identifier: GPL-3.0-or-later
//! Wire and on-disk types for remote management, the on-disk layout, and the
//! small filesystem helpers (`write_json_atomic`, path sanitising, hashing)
//! that sync and apply share.
//!
//! The wire format is the station protocol, `docs/station-protocol.md` in the
//! web platform repository. The on-disk files under `<appdata>/remote/`:
//!
//! - `staged.json` - a fully downloaded, verified deployment waiting for the
//!   next launcher start ([`StagedDeployment`]). Its existence implies the
//!   staged package trees match it.
//! - `applied.json` - the deployment applied at the last boot
//!   ([`AppliedDeployment`]); its `games` are the *managed* packages.
//! - `apply-journal.json` - the plan of an apply in progress
//!   ([`ApplyJournal`]); a crash mid-apply is finished from it on next boot.
//! - `sessions.jsonl` - the session outbox (see [`super::sessions`]).
//!
//! Package trees are staged under `<games>/.remote-staging/` so the final swap
//! is a same-filesystem `rename`; the loader ignores hidden folders.

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

fn default_mode() -> u32 {
    0o644
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    pub path: String,
    pub sha256: String,
    pub size: u64,
    #[serde(default = "default_mode")]
    pub mode: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageEntry {
    pub id: String,
    pub version: String,
    #[serde(default)]
    pub files: Vec<FileEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryEntry {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub games: Vec<String>,
    /// Game id → the launch options the category shows for it, 1-based, as
    /// in `config.yaml` ([`crate::config::CategoryConfig::launch_options`]).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub launch_options: BTreeMap<String, Vec<usize>>,
    /// The same options by their manifest `id`, which stays when they move:
    /// used for a game whose manifest has ids.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub launch_option_ids: BTreeMap<String, Vec<String>>,
}

/// `GET /deployment` response body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Deployment {
    pub revision: String,
    #[serde(default)]
    pub generated_at: Option<String>,
    #[serde(default)]
    pub categories: Vec<CategoryEntry>,
    #[serde(default)]
    pub games: Vec<PackageEntry>,
    /// Drafts admins try out here (`<slug>.preview`), in no category: shown
    /// only to the players the platform names (`GET /player` previews).
    /// [`screen_deployment`] moves them into `games` and keeps their ids in
    /// `preview_ids`, so staging and applying treat them like any package.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub previews: Vec<PackageEntry>,
    /// Never sent by the platform: which of `games` are previews.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub preview_ids: Vec<String>,
    /// Never sent by the platform: the packages [`screen_deployment`] took
    /// out, kept with the staged and applied deployment for the status report.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rejected: Vec<RejectedPackage>,
}

/// A package of the deployment the station refused, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RejectedPackage {
    pub id: String,
    pub error: String,
}

impl Deployment {
    pub fn package(&self, id: &str) -> Option<&PackageEntry> {
        self.games.iter().find(|g| g.id == id)
    }
}

/// `staged.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StagedDeployment {
    pub deployment: Deployment,
    pub staged_at: String,
    /// Package ids with a fresh tree under `.remote-staging/pkgs/<id>`. Every
    /// other package of the deployment is already applied unchanged.
    pub staged_packages: Vec<String>,
    /// Packages that stay in place and get single files back; those are
    /// staged under `.remote-staging/pkgs/<id>` too.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub repairs: Vec<Repair>,
}

/// Files to put back into a package folder (see [`super::repair`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Repair {
    /// The deployed package with only the files to put back.
    pub package: PackageEntry,
    /// The folder isn't managed yet: it had no manifest.
    pub adopt: bool,
    /// A broken file in a folder that can't be written to (copied in as root).
    /// It isn't among the files, so nothing is downloaded for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked: Option<String>,
}

/// `applied.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppliedDeployment {
    pub revision: String,
    #[serde(default)]
    pub generated_at: Option<String>,
    pub applied_at: String,
    pub categories: Vec<CategoryEntry>,
    /// The managed packages: installed by remote management and present in
    /// `games/`. Anything else in `games/` belongs to the operator.
    pub games: Vec<PackageEntry>,
    /// Packages of this revision the station refused ([`screen_deployment`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rejected: Vec<RejectedPackage>,
    /// Which of `games` are previews ([`Deployment::previews`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub previews: Vec<String>,
}

impl AppliedDeployment {
    pub fn package(&self, id: &str) -> Option<&PackageEntry> {
        self.games.iter().find(|g| g.id == id)
    }

    pub fn is_managed(&self, id: &str) -> bool {
        self.package(id).is_some()
    }
}

/// `apply-journal.json`: everything needed to finish an interrupted apply
/// without `staged.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyJournal {
    pub staged: StagedDeployment,
    /// Packages whose staged tree replaces (or creates) `games/<id>`.
    pub replace: Vec<String>,
    /// Managed packages no longer deployed.
    pub remove: Vec<String>,
    /// Deployed packages already applied unchanged.
    pub keep: Vec<String>,
    /// Packages that get files back ([`StagedDeployment::repairs`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub repair: Vec<String>,
}

/// Where remote management keeps its state.
#[derive(Debug, Clone)]
pub struct RemotePaths {
    /// `<appdata>/remote`
    pub dir: PathBuf,
    /// The live `games/` directory.
    pub games: PathBuf,
    /// `<games>/.remote-staging`
    pub staging: PathBuf,
}

pub const STAGING_DIR_NAME: &str = ".remote-staging";

impl RemotePaths {
    pub fn new(app_data_dir: &Path, games_dir: &Path) -> Self {
        Self {
            dir: app_data_dir.join("remote"),
            games: games_dir.to_path_buf(),
            staging: games_dir.join(STAGING_DIR_NAME),
        }
    }
    pub fn staged_json(&self) -> PathBuf {
        self.dir.join("staged.json")
    }
    pub fn applied_json(&self) -> PathBuf {
        self.dir.join("applied.json")
    }
    /// The platform config revision last written to `config.yaml`
    /// ([`super::station_config`]).
    pub fn config_json(&self) -> PathBuf {
        self.dir.join("config.json")
    }
    pub fn journal_json(&self) -> PathBuf {
        self.dir.join("apply-journal.json")
    }
    pub fn outbox(&self) -> PathBuf {
        self.dir.join("sessions.jsonl")
    }
    /// Incidents waiting to be uploaded ([`super::incidents`]).
    pub fn incidents_outbox(&self) -> PathBuf {
        self.dir.join("incidents.jsonl")
    }
    /// The usage counters the platform hasn't got yet ([`super::usage`]).
    pub fn usage_json(&self) -> PathBuf {
        self.dir.join("usage.json")
    }
    pub fn pkgs_dir(&self) -> PathBuf {
        self.staging.join("pkgs")
    }
    pub fn staged_pkg(&self, id: &str) -> PathBuf {
        self.pkgs_dir().join(id)
    }
    pub fn downloads_dir(&self) -> PathBuf {
        self.staging.join("downloads")
    }
    pub fn trash_dir(&self) -> PathBuf {
        self.staging.join("trash")
    }
    pub fn live_pkg(&self, id: &str) -> PathBuf {
        self.games.join(id)
    }
    /// The signed-in player's session (token included), `0600`.
    pub fn player_json(&self) -> PathBuf {
        self.dir.join("player.json")
    }
    /// Screenshots and memory cards waiting to be uploaded.
    pub fn uploads_outbox(&self) -> PathBuf {
        self.dir.join("uploads.jsonl")
    }
    /// Content-addressed copies of the files the upload outbox references.
    pub fn upload_blobs_dir(&self) -> PathBuf {
        self.dir.join("upload-blobs")
    }
    pub fn screenshots_dir(&self) -> PathBuf {
        self.dir.join("screenshots")
    }
    /// The emulators' own memory-card folder settings, restored for guests.
    pub fn emulator_guest_json(&self) -> PathBuf {
        self.dir.join("emulator-guest.json")
    }
    pub fn players_dir(&self) -> PathBuf {
        self.dir.join("players")
    }
    /// The player's slot a running game has mounted ([`super::saves`]).
    pub fn mounted_save(&self) -> PathBuf {
        self.dir.join("mounted-save.json")
    }
    /// The station's copies of the games' common saves ([`super::saves`]).
    pub fn common_saves_dir(&self) -> PathBuf {
        self.dir.join("common-saves")
    }
    /// The station's own save files, set aside while a player's are in
    /// place ([`super::saves`]).
    pub fn guest_saves_dir(&self) -> PathBuf {
        self.dir.join("guest-saves")
    }
}

/// Validates a package-relative file path from the deployment and turns it
/// into a relative [`PathBuf`] that cannot leave the package folder.
pub fn sanitize_rel_path(raw: &str) -> Result<PathBuf, String> {
    if raw.is_empty() {
        return Err("empty file path".into());
    }
    if raw.len() > 1024 {
        return Err(format!("file path too long ({} bytes)", raw.len()));
    }
    if raw.contains('\0') || raw.contains('\\') {
        return Err(format!(
            "file path '{raw}' contains a NUL byte or backslash"
        ));
    }
    if raw.starts_with('/') {
        return Err(format!("file path '{raw}' is absolute"));
    }
    let mut out = PathBuf::new();
    for part in raw.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return Err(format!(
                "file path '{raw}' has an empty, '.' or '..' segment"
            ));
        }
        if part.len() > 255 {
            return Err(format!("file path '{raw}' has a segment over 255 bytes"));
        }
        out.push(part);
    }
    // Belt and braces: whatever `Path` makes of it must be plain components.
    if !out.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(format!("file path '{raw}' escapes the package folder"));
    }
    Ok(out)
}

pub fn is_valid_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Revisions travel in `If-None-Match` / `ETag` and end up in log lines, so
/// they must stay printable and quote-free.
fn is_valid_revision(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_graphic() && b != b'"' && b != b'\\')
}

/// Checks a deployment before anything is staged. A problem with the
/// deployment itself (revision, categories) refuses all of it; a problem with
/// one package (a bad id, a path that escapes it, a malformed hash) only takes
/// that package out - it keeps the version `applied` has, if any - so one broken
/// game can't hold up every other update of the station. The packages taken out
/// are listed in `rejected`.
pub fn screen_deployment(
    mut dep: Deployment,
    applied: Option<&AppliedDeployment>,
) -> Result<Deployment, String> {
    if !is_valid_revision(&dep.revision) {
        return Err(format!("invalid revision {:?}", dep.revision));
    }
    let mut cat_ids = std::collections::HashSet::new();
    for c in &dep.categories {
        if c.id.trim().is_empty() {
            return Err(format!("category '{}' has an empty id", c.label));
        }
        if !cat_ids.insert(c.id.as_str()) {
            return Err(format!("category id '{}' is listed twice", c.id));
        }
    }
    let mut ids = std::collections::HashSet::new();
    let mut games: Vec<PackageEntry> = Vec::new();
    let mut rejected = Vec::new();
    let previews: Vec<PackageEntry> = std::mem::take(&mut dep.previews);
    let mut preview_ids = std::mem::take(&mut dep.preview_ids);
    let packages = std::mem::take(&mut dep.games)
        .into_iter()
        .map(|p| (p, false))
        .chain(previews.into_iter().map(|p| (p, true)));
    for (pkg, preview) in packages {
        let problem = if ids.insert(pkg.id.clone()) {
            check_package(&pkg).err()
        } else {
            Some("listed twice".to_string())
        };
        let Some(error) = problem else {
            if preview {
                preview_ids.push(pkg.id.clone());
            }
            games.push(pkg);
            continue;
        };
        log::warn!(
            "remote: refusing package {:?} of revision {}: {error}",
            pkg.id,
            dep.revision
        );
        if let Some(old) = applied.and_then(|a| a.package(&pkg.id)) {
            if !games.iter().any(|g| g.id == old.id) {
                games.push(old.clone());
                if preview {
                    preview_ids.push(old.id.clone());
                }
            }
        }
        rejected.push(RejectedPackage { id: pkg.id, error });
    }
    games.sort_by(|a, b| a.id.cmp(&b.id));
    // A preview never takes the place of a category's game.
    let listed: std::collections::HashSet<&str> = dep
        .categories
        .iter()
        .flat_map(|c| c.games.iter().map(String::as_str))
        .collect();
    preview_ids.retain(|id| !listed.contains(id.as_str()) && games.iter().any(|g| &g.id == id));
    preview_ids.sort();
    preview_ids.dedup();
    dep.games = games;
    dep.preview_ids = preview_ids;
    dep.rejected = rejected;
    Ok(dep)
}

fn check_package(pkg: &PackageEntry) -> Result<(), String> {
    if !crate::games::is_valid_game_id(&pkg.id) {
        return Err("invalid package id".into());
    }
    let mut paths = std::collections::HashSet::new();
    for f in &pkg.files {
        let rel = sanitize_rel_path(&f.path)?;
        if !is_valid_sha256(&f.sha256) {
            return Err(format!("file '{}' has an invalid sha256", f.path));
        }
        if !paths.insert(rel) {
            return Err(format!("file '{}' is listed twice", f.path));
        }
    }
    // `a` next to `a/b`: the tree can't be created.
    for rel in &paths {
        if let Some(clash) = rel.ancestors().skip(1).find(|a| paths.contains(*a)) {
            return Err(format!("'{}' is both a file and a folder", clash.display()));
        }
    }
    Ok(())
}

/// `map_err` helper: `"<what> <path>: <error>"`.
pub fn io_err<'a>(
    what: &'static str,
    path: &'a Path,
) -> impl FnOnce(std::io::Error) -> String + 'a {
    move |e| format!("{what} {}: {e}", path.display())
}

pub fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// `None` when the file doesn't exist.
pub fn read_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, String> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|e| format!("{} is corrupt: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

/// Temp file + fsync + rename + directory fsync, so a power cut leaves either
/// the old or the new file, never a truncated one.
pub fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> std::io::Result<()> {
    let json = serde_json::to_vec_pretty(value).map_err(std::io::Error::other)?;
    write_atomic(path, &json)
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = parent.join(format!(".{file_name}.{}.tmp", std::process::id()));
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    fsync_dir(parent);
    Ok(())
}

/// Removes `path` if it exists and makes the removal durable.
pub fn remove_file_durable(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => {
            if let Some(parent) = path.parent() {
                fsync_dir(parent);
            }
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

pub fn fsync_dir(dir: &Path) {
    if let Ok(d) = std::fs::File::open(dir) {
        let _ = d.sync_all();
    }
}

/// Flushes the whole filesystem holding `path` (`syncfs(2)`): one call makes
/// every rename and file write under the staging/games tree durable before
/// the JSON that describes them is written.
pub fn syncfs(path: &Path) {
    use std::os::fd::AsRawFd;
    if let Ok(f) = std::fs::File::open(path) {
        // SAFETY: `f` is an open descriptor for the duration of the call.
        unsafe {
            libc::syncfs(f.as_raw_fd());
        }
    }
}

pub fn remove_dir_all_if_exists(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

pub fn to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0xf) as usize] as char);
    }
    s
}

pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(to_hex(&hasher.finalize()))
}

/// Unix permission bits for a deployed file. setuid/setgid/sticky are never
/// honoured from the network.
pub fn file_mode(mode: u32) -> u32 {
    mode & 0o777
}

/// The start of a text the platform takes at most `max` characters of. It
/// counts UTF-16 units: two for an emoji.
pub fn truncate_chars(s: &str, max: usize) -> String {
    let mut units = 0;
    s.chars()
        .take_while(|c| {
            units += c.len_utf16();
            units <= max
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

    fn dep_with_paths(paths: &[&str]) -> Deployment {
        Deployment {
            revision: "rev1".into(),
            generated_at: None,
            categories: vec![],
            games: vec![PackageEntry {
                id: "celeste".into(),
                version: "v1".into(),
                files: paths
                    .iter()
                    .map(|p| FileEntry {
                        path: p.to_string(),
                        sha256: SHA.into(),
                        size: 0,
                        mode: 0o644,
                    })
                    .collect(),
            }],
            rejected: vec![],
            previews: vec![],
            preview_ids: vec![],
        }
    }

    #[test]
    fn texts_are_cut_the_way_the_platform_counts_them() {
        let units = |s: &str| s.encode_utf16().count();
        // 300 characters, 301 UTF-16 units: a game's last line with this was
        // refused, and the crash never got there.
        let line = format!("{}\u{1f3ae}\u{1f3ae}", "x".repeat(299));
        assert_eq!(truncate_chars(&line, 300), "x".repeat(299));
        assert_eq!(truncate_chars(&line, 301), line[..line.len() - 4]);
        assert_eq!(units(&truncate_chars(&"\u{1f3ae}".repeat(300), 300)), 300);
        assert_eq!(truncate_chars("Pokémon", 7), "Pokémon");
        assert_eq!(truncate_chars("Pokémon", 4), "Poké");
    }

    // REMOTE-01: deployment paths can never leave the package folder.
    #[test]
    fn sanitize_rel_path_accepts_plain_relative_paths() {
        assert_eq!(
            sanitize_rel_path("manifest.yaml").unwrap(),
            PathBuf::from("manifest.yaml")
        );
        assert_eq!(
            sanitize_rel_path("build/bin/Game.x86_64").unwrap(),
            PathBuf::from("build/bin/Game.x86_64")
        );
        assert_eq!(
            sanitize_rel_path(".hidden/file..txt").unwrap(),
            PathBuf::from(".hidden/file..txt")
        );
    }

    #[test]
    fn sanitize_rel_path_rejects_escapes() {
        for bad in [
            "",
            "/etc/passwd",
            "../outside",
            "a/../../b",
            "a/./b",
            ".",
            "..",
            "a//b",
            "a/",
            "a\\..\\b",
            "nul\0byte",
        ] {
            assert!(sanitize_rel_path(bad).is_err(), "{bad:?} must be rejected");
        }
        assert!(sanitize_rel_path(&"a".repeat(256)).is_err());
    }

    /// The ids of the packages left in, and of those refused.
    fn screened(d: Deployment, applied: Option<&AppliedDeployment>) -> (Vec<String>, Vec<String>) {
        let d = screen_deployment(d, applied).unwrap();
        (
            d.games.iter().map(|g| g.id.clone()).collect(),
            d.rejected.iter().map(|r| r.id.clone()).collect(),
        )
    }

    #[test]
    fn a_bad_package_is_taken_out_not_the_whole_deployment() {
        let ok = || {
            dep_with_paths(&["manifest.yaml", "a/b.jpg"])
                .games
                .remove(0)
        };
        let with = |files: &[&str]| {
            let mut g = dep_with_paths(files).games.remove(0);
            g.id = "broken".into();
            g
        };
        let mut d = dep_with_paths(&["manifest.yaml"]);
        d.games = vec![ok()];
        assert_eq!(screened(d.clone(), None), (vec!["celeste".into()], vec![]));

        for bad in [
            with(&["../x"]),
            with(&["a", "a"]),
            with(&["a", "a/b"]),
            with(&["a/b/c", "a/b"]),
        ] {
            let mut d = d.clone();
            d.games.push(bad);
            assert_eq!(
                screened(d, None),
                (vec!["celeste".into()], vec!["broken".into()])
            );
        }
        let mut bad = with(&["a"]);
        bad.files[0].sha256 = "ABC".into();
        let mut d2 = d.clone();
        d2.games.push(bad);
        assert_eq!(screened(d2, None).1, ["broken"]);

        let mut bad = with(&["a"]);
        bad.id = "../evil".into();
        let mut d2 = d.clone();
        d2.games.push(bad);
        assert_eq!(screened(d2, None).1, ["../evil"]);

        let mut d2 = d.clone();
        d2.games.push(ok());
        assert_eq!(
            screened(d2, None),
            (vec!["celeste".into()], vec!["celeste".into()])
        );
    }

    #[test]
    fn previews_are_staged_like_games_and_remembered() {
        let pkg = |id: &str| {
            let mut g = dep_with_paths(&["manifest.yaml"]).games.remove(0);
            g.id = id.into();
            g
        };
        let mut d = dep_with_paths(&["manifest.yaml"]);
        d.previews = vec![pkg("ico.preview"), pkg("bad/id")];
        let d = screen_deployment(d, None).unwrap();
        let ids: Vec<_> = d.games.iter().map(|g| g.id.as_str()).collect();
        assert_eq!(ids, ["celeste", "ico.preview"]);
        assert_eq!(d.preview_ids, ["ico.preview"]);
        assert!(d.previews.is_empty());
        assert_eq!(d.rejected[0].id, "bad/id");
        // Screening a screened deployment keeps its previews.
        let again = screen_deployment(d.clone(), None).unwrap();
        assert_eq!((again.games, again.preview_ids), (d.games, d.preview_ids));
    }

    #[test]
    fn a_preview_never_shadows_a_listed_game() {
        let mut d = dep_with_paths(&["manifest.yaml"]);
        d.categories = vec![CategoryEntry {
            id: "party".into(),
            label: "Party".into(),
            games: vec!["celeste".into()],
            launch_options: Default::default(),
            launch_option_ids: Default::default(),
        }];
        // The same id as a game: refused as listed twice.
        d.previews = vec![d.games[0].clone()];
        let d = screen_deployment(d, None).unwrap();
        assert_eq!(d.games.len(), 1);
        assert!(d.preview_ids.is_empty());
        assert_eq!(d.rejected[0].error, "listed twice");
    }

    #[test]
    fn a_previous_preview_stays_a_preview_when_its_update_is_refused() {
        let mut installed = dep_with_paths(&["manifest.yaml"]).games.remove(0);
        installed.id = "ico.preview".into();
        let applied = AppliedDeployment {
            revision: "r0".into(),
            generated_at: None,
            applied_at: now_iso(),
            categories: vec![],
            games: vec![installed.clone()],
            rejected: vec![],
            previews: vec!["ico.preview".into()],
        };
        let mut broken = installed.clone();
        broken.files[0].path = "../x".into();
        let mut d = dep_with_paths(&["manifest.yaml"]);
        d.games.clear();
        d.previews = vec![broken];
        let d = screen_deployment(d, Some(&applied)).unwrap();
        assert_eq!(d.games, [installed]);
        assert_eq!(d.preview_ids, ["ico.preview"]);
    }

    #[test]
    fn a_refused_update_keeps_the_installed_version() {
        let mut installed = dep_with_paths(&["manifest.yaml"]).games.remove(0);
        installed.version = "old".into();
        let applied = AppliedDeployment {
            revision: "r0".into(),
            generated_at: None,
            applied_at: now_iso(),
            categories: vec![],
            games: vec![installed.clone()],
            rejected: vec![],
            previews: vec![],
        };
        let d = dep_with_paths(&["a", "a/b"]);
        let d = screen_deployment(d, Some(&applied)).unwrap();
        assert_eq!(d.games, [installed]);
        assert_eq!(d.rejected[0].error, "'a' is both a file and a folder");
    }

    #[test]
    fn problems_of_the_deployment_itself_refuse_all_of_it() {
        let mut d = dep_with_paths(&["a"]);
        d.revision = "has\"quote".into();
        assert!(screen_deployment(d, None).is_err());
        let mut d = dep_with_paths(&["a"]);
        d.categories = vec![
            CategoryEntry {
                id: "x".into(),
                label: "X".into(),
                games: vec![],
                launch_options: Default::default(),
                launch_option_ids: Default::default(),
            },
            CategoryEntry {
                id: "x".into(),
                label: "Y".into(),
                games: vec![],
                launch_options: Default::default(),
                launch_option_ids: Default::default(),
            },
        ];
        assert!(screen_deployment(d, None).is_err());
    }

    // REMOTE-02: staged.json / applied.json round-trip.
    #[test]
    fn staged_and_applied_json_round_trip() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut dep = dep_with_paths(&["manifest.yaml"]);
        dep.categories.push(CategoryEntry {
            id: "party".into(),
            label: "Party games".into(),
            games: vec!["celeste".into()],
            launch_options: Default::default(),
            launch_option_ids: Default::default(),
        });
        let staged = StagedDeployment {
            deployment: dep.clone(),
            staged_at: now_iso(),
            staged_packages: vec!["celeste".into()],
            repairs: vec![Repair {
                package: dep.games[0].clone(),
                adopt: true,
                blocked: Some("manifest.yaml".into()),
            }],
        };
        let p = dir.path().join("remote/staged.json");
        write_json_atomic(&p, &staged).unwrap();
        assert_eq!(read_json::<StagedDeployment>(&p).unwrap(), Some(staged));

        let applied = AppliedDeployment {
            revision: dep.revision.clone(),
            generated_at: Some("2026-10-23T21:00:00.000Z".into()),
            applied_at: now_iso(),
            categories: dep.categories.clone(),
            games: dep.games.clone(),
            rejected: vec![],
            previews: vec![],
        };
        let p = dir.path().join("remote/applied.json");
        write_json_atomic(&p, &applied).unwrap();
        let back = read_json::<AppliedDeployment>(&p).unwrap().unwrap();
        assert_eq!(back, applied);
        assert!(back.is_managed("celeste"));
        assert!(!back.is_managed("other"));

        // No temp files survive.
        let leftovers: Vec<_> = std::fs::read_dir(dir.path().join("remote"))
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn deployment_parses_the_protocol_example() {
        let json = format!(
            r#"{{
              "revision": "9f2c",
              "generatedAt": "2026-10-23T21:00:00.000Z",
              "categories": [{{ "id": "party", "label": "Party games", "games": ["celeste"] }}],
              "games": [{{ "id": "celeste", "version": "51ab",
                "files": [{{ "path": "build/Celeste.x86_64", "sha256": "{SHA}", "size": 9, "mode": 493 }}] }}]
            }}"#
        );
        let dep: Deployment = serde_json::from_str(&json).unwrap();
        assert_eq!(dep.games[0].files[0].mode, 0o755);
        assert!(screen_deployment(dep, None).unwrap().rejected.is_empty());
    }

    #[test]
    fn read_json_missing_is_none_and_corrupt_is_err() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = dir.path().join("x.json");
        assert_eq!(read_json::<Deployment>(&p).unwrap(), None);
        std::fs::write(&p, "{nope").unwrap();
        assert!(read_json::<Deployment>(&p).is_err());
    }

    #[test]
    fn sha256_file_and_hex() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = dir.path().join("empty");
        std::fs::write(&p, b"").unwrap();
        assert_eq!(sha256_file(&p).unwrap(), SHA);
        assert_eq!(to_hex(&[0x00, 0xab, 0xff]), "00abff");
        assert_eq!(file_mode(0o4755), 0o755);
    }
}
