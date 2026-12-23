// SPDX-License-Identifier: GPL-3.0-or-later
//! Which files on the cabinet are a game's saved progress (`saves` in
//! `manifest.yaml`): one folder, and rules in the spirit of `.gitignore`,
//! except that they *include* files and `!` excludes them again.
//!
//! This module only knows rules, folders and files; whose progress is in
//! place when is decided by [`crate::remote::saves`]. The syntax is checked
//! by the same rules in `cli/src/lib/saveRules.ts` and the web platform's
//! `shared/utils/save-rules.ts`, and documented in `docs/game-packages.md`:
//! keep them in sync.

use crate::config::{expand_tilde, RunnersConfig};
use crate::remote::model::fsync_dir;
use crate::types::Launcher;
use serde::{Deserialize, Deserializer, Serialize};
use std::path::{Component, Path, PathBuf};

pub const MAX_RULES: usize = 50;
pub const MAX_RULE_LEN: usize = 512;
/// Longest path of a saved file below the save folder, in bytes.
pub const MAX_SAVE_PATH: usize = 512;
/// Entries looked at before giving up: the rules are too wide.
const MAX_SCANNED: usize = 50_000;

/// The folder of the emulator's own memory cards.
const MEMORY_CARDS: &str = "{memoryCards}";
/// The Windows environment of a Steam (Proton) or `proton` option: the
/// folder holding `drive_c`.
const PREFIX: &str = "{prefix}";

/// A file that is still being copied ([`copy`]); never part of a save.
const PARTIAL: &str = ".sidelauncher-partial";

/// `saves` of a manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveRules {
    pub folder: String,
    #[serde(deserialize_with = "one_or_many")]
    pub files: Vec<String>,
}

fn one_or_many<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany {
        One(String),
        Many(Vec<String>),
    }
    Ok(match OneOrMany::deserialize(d)? {
        OneOrMany::One(s) => s.lines().map(String::from).collect(),
        OneOrMany::Many(v) => v,
    })
}

impl SaveRules {
    /// Why the rules can't be used, if they can't.
    pub fn problem(&self) -> Option<String> {
        if let Err(e) = split_folder(&self.folder) {
            return Some(e);
        }
        Matcher::parse(&self.files).err()
    }

    /// The save folder below the package folder, when it is in there.
    pub fn folder_in_package(&self) -> Option<PathBuf> {
        match split_folder(&self.folder) {
            Ok((Base::Package, folder)) => Some(folder),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Base {
    Package,
    Home,
    Root,
    MemoryCards,
    Prefix,
}

/// `~/x`, `/x`, `{prefix}/x`, `{memoryCards}/x` or a folder of the package →
/// what it starts from and the rest.
fn split_folder(raw: &str) -> Result<(Base, PathBuf), String> {
    let folder = raw.trim();
    let bad = |why: &str| Err(format!("`saves.folder: {raw}` {why}"));
    if folder.is_empty() {
        return bad("is empty");
    }
    if folder.contains('\\') || folder.chars().any(char::is_control) {
        return bad("must use `/` between folders");
    }
    let (base, rest) = if let Some(rest) = folder.strip_prefix(MEMORY_CARDS) {
        (Base::MemoryCards, rest)
    } else if let Some(rest) = folder.strip_prefix(PREFIX) {
        (Base::Prefix, rest)
    } else if folder.starts_with('{') {
        return bad("starts with an unknown placeholder (`{memoryCards}` and `{prefix}` exist)");
    } else if let Some(rest) = folder.strip_prefix('~') {
        (Base::Home, rest)
    } else if folder.starts_with('/') {
        (Base::Root, folder)
    } else {
        (Base::Package, folder)
    };
    if !matches!(base, Base::Package) && !rest.is_empty() && !rest.starts_with('/') {
        return bad("needs a `/` after the placeholder or `~`");
    }
    let rest = rest.trim_start_matches('/');
    if base == Base::Root && rest.is_empty() {
        return bad("can't be the whole disk");
    }
    if rest.split('/').any(|s| s == "..") {
        return bad("can't contain `..`");
    }
    Ok((
        base,
        Path::new(rest)
            .components()
            .filter(|c| matches!(c, Component::Normal(_)))
            .collect(),
    ))
}

/// The Proton prefix of a `proton` launch option (`STEAM_COMPAT_DATA_PATH`).
pub fn proton_prefix(prefix: Option<&str>, exe: &str, runners: &RunnersConfig) -> String {
    match prefix {
        Some(p) => expand_tilde(p),
        None => {
            let exe = expand_tilde(exe);
            let name = Path::new(&exe)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("game");
            format!("{}/{name}", expand_tilde(&runners.proton.prefix_root))
        }
    }
}

/// The save folder on this cabinet for a launch with `launcher`; `None` when
/// its placeholder means nothing there (`{memoryCards}` of a Steam option).
/// `memory_cards` is the emulator's own card folder.
pub fn resolve_folder(
    rules: &SaveRules,
    package: &Path,
    launcher: &Launcher,
    runners: &RunnersConfig,
    memory_cards: Option<&Path>,
) -> Result<Option<PathBuf>, String> {
    let (base, rest) = split_folder(&rules.folder)?;
    let start = match base {
        Base::Package => Some(package.to_path_buf()),
        Base::Home => std::env::var_os("HOME").map(PathBuf::from),
        Base::Root => Some(PathBuf::from("/")),
        Base::MemoryCards => memory_cards.map(Path::to_path_buf),
        Base::Prefix => match launcher {
            Launcher::Proton { exe, prefix, .. } => Some(PathBuf::from(format!(
                "{}/pfx",
                proton_prefix(prefix.as_deref(), exe, runners)
            ))),
            Launcher::Steam { app_id, .. } => {
                crate::steam::find_appmanifest(*app_id).and_then(|manifest| {
                    Some(manifest.parent()?.join(format!("compatdata/{app_id}/pfx")))
                })
            }
            _ => None,
        },
    };
    Ok(start.map(|s| s.join(rest)))
}

// ── Rules ───────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
struct Rule {
    /// `!`: takes files out again.
    exclude: bool,
    /// Has a `/` before its end: counts from the save folder. Otherwise the
    /// name may be at any depth.
    anchored: bool,
    /// Ends in `/`: a folder (and everything in it).
    folder: bool,
    segments: Vec<String>,
}

impl Rule {
    /// `None` for a blank line or a comment.
    fn parse(raw: &str) -> Result<Option<Self>, String> {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            return Ok(None);
        }
        let bad = |why: &str| Err(format!("save rule `{line}` {why}"));
        if line.len() > MAX_RULE_LEN {
            return bad("is too long");
        }
        if line.contains('\\') || line.chars().any(char::is_control) {
            return bad("must use `/` between folders");
        }
        let (exclude, body) = match line.strip_prefix('!') {
            Some(rest) => (true, rest.trim_start()),
            None => (false, line),
        };
        if body.starts_with('~') || body.starts_with('{') {
            return bad("must be relative to the save folder");
        }
        let body = body.strip_prefix("./").unwrap_or(body);
        let folder = body.ends_with('/');
        let inner = body.trim_end_matches('/');
        let anchored = inner.contains('/');
        let inner = inner.strip_prefix('/').unwrap_or(inner);
        if inner.is_empty() {
            return bad("names no file");
        }
        let segments: Vec<String> = inner.split('/').map(String::from).collect();
        if segments
            .iter()
            .any(|s| s.is_empty() || s == "." || s == "..")
        {
            return bad("can't contain `.`, `..` or empty folder names");
        }
        Ok(Some(Self {
            exclude,
            anchored,
            folder,
            segments,
        }))
    }

    /// Whether the rule names `path` itself or a folder it is in.
    fn hits(&self, path: &[&str], is_folder: bool) -> bool {
        (1..=path.len()).any(|len| {
            if self.folder && len == path.len() && !is_folder {
                return false;
            }
            if self.anchored {
                match_segments(&self.segments, &path[..len])
            } else {
                glob(&self.segments[0], path[len - 1])
            }
        })
    }

    /// Whether something inside the folder `path` could still match.
    fn reaches_into(&self, path: &[&str]) -> bool {
        !self.anchored || self.hits(path, true) || leads_to(&self.segments, path)
    }
}

/// Goes back to the last `**` only, like [`glob`] to the last `*`: trying every
/// way to spread the folders over all of them takes minutes for `**/**/**/x`.
fn match_segments(pattern: &[String], path: &[&str]) -> bool {
    let (mut pi, mut ni) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while ni < path.len() {
        match pattern.get(pi) {
            // At the end: everything inside, not the folder itself.
            Some(p) if p == "**" && pi + 1 == pattern.len() => return true,
            Some(p) if p == "**" => {
                star = Some((pi, ni));
                pi += 1;
            }
            Some(p) if glob(p, path[ni]) => {
                pi += 1;
                ni += 1;
            }
            _ => {
                let Some((star_pi, star_ni)) = star else {
                    return false;
                };
                star = Some((star_pi, star_ni + 1));
                pi = star_pi + 1;
                ni = star_ni + 1;
            }
        }
    }
    pi == pattern.len()
}

fn leads_to(pattern: &[String], path: &[&str]) -> bool {
    let Some((name, more)) = path.split_first() else {
        return !pattern.is_empty();
    };
    match pattern.split_first() {
        None => false,
        Some((p, _)) if p == "**" => true,
        Some((p, rest)) => glob(p, name) && leads_to(rest, more),
    }
}

/// One name against `*`, `?` and `[a-z]` / `[!a-z]`. Case-sensitive.
fn glob(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let n: Vec<char> = name.chars().collect();
    let (mut pi, mut ni) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while ni < n.len() {
        if p.get(pi) == Some(&'*') {
            star = Some((pi, ni));
            pi += 1;
            continue;
        }
        if let Some(next) = match_one(&p, pi, n[ni]) {
            pi = next;
            ni += 1;
            continue;
        }
        let Some((star_pi, star_ni)) = star else {
            return false;
        };
        star = Some((star_pi, star_ni + 1));
        pi = star_pi + 1;
        ni = star_ni + 1;
    }
    p[pi..].iter().all(|c| *c == '*')
}

/// The pattern index after the element at `i` if it matches `c`.
fn match_one(p: &[char], i: usize, c: char) -> Option<usize> {
    match p.get(i)? {
        '?' => Some(i + 1),
        '[' => {
            let negated = matches!(p.get(i + 1), Some('!' | '^'));
            let first = i + 1 + usize::from(negated);
            // A `]` right after the opening is a member, as in a shell.
            let Some(close) = (first + 1..p.len()).find(|j| p[*j] == ']') else {
                return (c == '[').then_some(i + 1);
            };
            let set = &p[first..close];
            let mut found = false;
            let mut j = 0;
            while j < set.len() {
                if j + 2 < set.len() && set[j + 1] == '-' {
                    found |= (set[j]..=set[j + 2]).contains(&c);
                    j += 3;
                } else {
                    found |= set[j] == c;
                    j += 1;
                }
            }
            (found != negated).then_some(close + 1)
        }
        literal => (*literal == c).then_some(i + 1),
    }
}

#[derive(Debug, Clone)]
pub struct Matcher(Vec<Rule>);

impl Matcher {
    pub fn parse(lines: &[String]) -> Result<Self, String> {
        let mut rules = Vec::new();
        for line in lines {
            rules.extend(Rule::parse(line)?);
        }
        if rules.len() > MAX_RULES {
            return Err(format!("`saves.files` has more than {MAX_RULES} rules"));
        }
        if rules.iter().all(|r| r.exclude) {
            return Err("`saves.files` includes nothing".into());
        }
        Ok(Self(rules))
    }

    /// Whether the file `path` (relative, `/`-separated) is part of the
    /// save: the last rule that names it, or a folder it is in, decides.
    pub fn matches(&self, path: &str) -> bool {
        let segments: Vec<&str> = path.split('/').collect();
        self.0
            .iter()
            .rev()
            .find(|r| r.hits(&segments, false))
            .is_some_and(|r| !r.exclude)
    }

    fn reaches_into(&self, folder: &[&str]) -> bool {
        self.0.iter().any(|r| !r.exclude && r.reaches_into(folder))
    }
}

/// A path of a saved file below its folder. The platform's
/// `isValidSavePath`: a name one side accepts and the other refuses would be
/// a save that never uploads.
pub fn is_valid_save_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= MAX_SAVE_PATH
        && !path.contains('\\')
        && !path.chars().any(|c| c.is_ascii_control())
        && path
            .split('/')
            .all(|s| !s.is_empty() && s != "." && s != ".." && s.len() <= 255)
}

// ── Files ───────────────────────────────────────────────────────────────────

/// Places a save rule never reaches, whatever a manifest says: the
/// launcher's own data (station and player tokens, other players' saves),
/// keys, and what the desktop runs at login.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OffLimits {
    folders: Vec<PathBuf>,
    /// Inside one of `folders`, but allowed: the game's own package.
    package: PathBuf,
    /// Files and folders of the package that are no progress: what the game
    /// starts from, and the presets.
    files: Vec<PathBuf>,
}

fn real(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

impl OffLimits {
    pub fn new(app_data: &Path, package: &Path, launcher: &Launcher, presets: &[PathBuf]) -> Self {
        let mut folders = vec![real(app_data)];
        if let Some(parent) = package.parent() {
            folders.push(real(parent));
        }
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            for rel in [
                ".ssh",
                ".gnupg",
                ".config/autostart",
                ".config/systemd",
                ".config/environment.d",
            ] {
                folders.push(real(&home.join(rel)));
            }
        }
        let mut files = vec![
            package.join(crate::games::MANIFEST_FILE),
            package.join(crate::games::HELP_FILE),
        ];
        match launcher {
            Launcher::Executable { path, .. } => files.push(PathBuf::from(path)),
            Launcher::Proton { exe, .. } => files.push(PathBuf::from(exe)),
            Launcher::Pcsx2 { iso_path, .. } | Launcher::DuckStation { iso_path, .. } => {
                files.push(PathBuf::from(iso_path))
            }
            Launcher::Steam { .. } => {}
        }
        files.extend_from_slice(presets);
        Self {
            folders,
            package: real(package),
            files: files.iter().map(|f| real(f)).collect(),
        }
    }

    pub fn covers(&self, path: &Path) -> bool {
        if self.files.iter().any(|f| path.starts_with(f)) {
            return true;
        }
        !path.starts_with(&self.package) && self.folders.iter().any(|f| path.starts_with(f))
    }
}

/// The files below `root` the rules name, sorted, as relative paths.
/// Symbolic links are never followed or included.
pub fn scan(root: &Path, matcher: &Matcher, off_limits: &OffLimits) -> Result<Vec<String>, String> {
    scan_all(root, matcher, off_limits).map(|(files, _)| files)
}

/// [`scan`], and what else the rules name but no save can hold: links, special
/// files and names the platform refuses.
pub fn scan_all(
    root: &Path,
    matcher: &Matcher,
    off_limits: &OffLimits,
) -> Result<(Vec<String>, Vec<String>), String> {
    let root = match root.canonicalize() {
        Ok(r) => r,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Default::default()),
        Err(e) => return Err(format!("{}: {e}", root.display())),
    };
    let (mut files, mut left_out) = walk(
        &root,
        |path, segments| !off_limits.covers(path) && matcher.reaches_into(segments),
        |_, kind| kind.is_file(),
    )?;
    let named = |rel: &String| matcher.matches(rel) && !off_limits.covers(&root.join(rel));
    files.retain(named);
    left_out.retain(named);
    Ok((files, left_out))
}

/// The symbolic links below `root` leading into the folder `into`: the
/// player's linked files, also where the game moved them to a name the rules
/// don't include. Without a folder off limits below it, `root` is the game's
/// own and searched as a whole; the home folder isn't, nor one that is too
/// full: only where the rules lead.
pub fn links_into(
    root: &Path,
    matcher: &Matcher,
    off_limits: &OffLimits,
    into: &Path,
) -> Result<Vec<String>, String> {
    let links = |everywhere: bool| {
        walk(
            root,
            |path, segments| {
                !off_limits.covers(path) && (everywhere || matcher.reaches_into(segments))
            },
            |path, kind| {
                kind.is_symlink() && std::fs::read_link(path).is_ok_and(|to| to.starts_with(into))
            },
        )
        .map(|(links, _)| links)
    };
    if off_limits.folders.iter().any(|f| f.starts_with(root)) {
        return links(false);
    }
    links(true).or_else(|_| links(false))
}

/// Every file below `root`, sorted, as relative paths.
pub fn list_tree(root: &Path) -> Result<Vec<String>, String> {
    if !root.exists() {
        return Ok(Vec::new());
    }
    walk(root, |_, _| true, |_, kind| kind.is_file()).map(|(files, _)| files)
}

/// What is `wanted` below `root`, and what isn't: links, special files and
/// invalid names, but no plain files. Both sorted, as relative paths.
fn walk(
    root: &Path,
    enter: impl Fn(&Path, &[&str]) -> bool,
    wanted: impl Fn(&Path, std::fs::FileType) -> bool,
) -> Result<(Vec<String>, Vec<String>), String> {
    let mut out = Vec::new();
    let mut rest = Vec::new();
    let mut seen = 0usize;
    let mut todo = vec![String::new()];
    while let Some(rel) = todo.pop() {
        let dir = root.join(&rel);
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            // Gone meanwhile, or not ours to read: not part of a save.
            Err(e)
                if !rel.is_empty()
                    && matches!(
                        e.kind(),
                        std::io::ErrorKind::NotFound | std::io::ErrorKind::PermissionDenied
                    ) =>
            {
                continue
            }
            Err(e) => return Err(format!("{}: {e}", dir.display())),
        };
        for entry in entries {
            let entry = entry.map_err(|e| format!("{}: {e}", dir.display()))?;
            seen += 1;
            if seen > MAX_SCANNED {
                return Err(format!(
                    "more than {MAX_SCANNED} files below {} - make the save rules narrower",
                    root.display()
                ));
            }
            let name = entry.file_name();
            if name == PARTIAL {
                continue;
            }
            let shown = name.to_string_lossy();
            let path = if rel.is_empty() {
                shown.into_owned()
            } else {
                format!("{rel}/{shown}")
            };
            if name.to_str().is_none() || !is_valid_save_path(&path) {
                rest.push(path);
                continue;
            }
            let kind = entry
                .file_type()
                .map_err(|e| format!("{}: {e}", entry.path().display()))?;
            if wanted(&entry.path(), kind) {
                out.push(path);
            } else if kind.is_dir() {
                let segments: Vec<&str> = path.split('/').collect();
                if enter(&entry.path(), &segments) {
                    todo.push(path);
                }
            } else if !kind.is_file() {
                rest.push(path);
            }
        }
    }
    out.sort();
    rest.sort();
    Ok((out, rest))
}

/// `root/rel` for writing: its folders are created, and none of them may be
/// a symbolic link leading elsewhere. A folder of that name without a file in
/// it goes: another save had files there (a memory card is one file or a
/// folder of files).
fn target(root: &Path, rel: &str) -> Result<PathBuf, String> {
    if !is_valid_save_path(rel) {
        return Err(format!("'{rel}' is not a valid save path"));
    }
    let mut dir = root.to_path_buf();
    let mut segments: Vec<&str> = rel.split('/').collect();
    let name = segments.pop().unwrap_or_default();
    for s in segments {
        dir.push(s);
        if std::fs::symlink_metadata(&dir).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(format!("{} is a symbolic link", dir.display()));
        }
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let path = dir.join(name);
    if std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir()) {
        // If it can't be removed, writing the file says why.
        let _ = remove_empty_folder(&path);
    }
    Ok(path)
}

/// Removes `dir` if there is no file in it, at any depth.
fn remove_empty_folder(dir: &Path) -> std::io::Result<()> {
    let mut folders = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            return Err(std::io::ErrorKind::DirectoryNotEmpty.into());
        }
        folders.push(entry.path());
    }
    for folder in folders {
        remove_empty_folder(&folder)?;
    }
    std::fs::remove_dir(dir)
}

/// Copies `from/rel` to `to/rel`, keeping its modification time (some games
/// list their saves by it).
pub fn copy_file(from: &Path, to: &Path, rel: &str) -> Result<(), String> {
    let source = from.join(rel);
    let dest = target(to, rel)?;
    if std::fs::symlink_metadata(&dest).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(format!("{} is a symbolic link", dest.display()));
    }
    copy(&source, &dest).map_err(|e| format!("cannot copy {}: {e}", source.display()))
}

/// Puts a copy of `source` in the place of `dest`, in one step: with a full
/// disk or a power cut, `dest` stays what it was.
fn copy(source: &Path, dest: &Path) -> std::io::Result<()> {
    let partial = dest.with_file_name(PARTIAL);
    // One that was left behind; whatever it is, nothing is written through it.
    let _ = std::fs::remove_file(&partial);
    let written = copy_whole(source, &partial).and_then(|()| std::fs::rename(&partial, dest));
    if written.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    written
}

fn copy_whole(source: &Path, dest: &Path) -> std::io::Result<()> {
    let modified = std::fs::metadata(source).and_then(|m| m.modified());
    std::fs::copy(source, dest)?;
    // Opened for reading, because the copy is write-protected if the save is.
    let copied = std::fs::File::open(dest)?;
    if let Ok(time) = modified {
        let _ = copied.set_modified(time);
    }
    copied.sync_all()
}

/// Has `from/rel` in `to` as well, for a folder that takes the place of
/// `from`: as the same file where that is possible.
pub fn share_file(from: &Path, to: &Path, rel: &str) -> Result<(), String> {
    if std::fs::hard_link(from.join(rel), target(to, rel)?).is_ok() {
        return Ok(());
    }
    copy_file(from, to, rel)
}

/// Makes `to/rel` a symbolic link to `from/rel` (`from` is absolute).
pub fn link_file(from: &Path, to: &Path, rel: &str) -> Result<(), String> {
    let dest = target(to, rel)?;
    std::os::unix::fs::symlink(from.join(rel), &dest)
        .map_err(|e| format!("cannot link {}: {e}", dest.display()))
}

/// Replaces the link `root/rel` by a copy of the file it leads to, in one
/// step. A link to nothing is removed.
pub fn detach_link(root: &Path, rel: &str) -> Result<(), String> {
    let link = root.join(rel);
    let err = |e: std::io::Error| format!("cannot detach {}: {e}", link.display());
    let source = std::fs::read_link(&link).map_err(err)?;
    if !source.exists() {
        log::warn!("{} led to a file that is gone", link.display());
        return std::fs::remove_file(&link).map_err(err);
    }
    copy(&source, &link).map_err(err)
}

/// Moves `from/rel` to `to/rel`, also across file systems.
pub fn move_file(from: &Path, to: &Path, rel: &str) -> Result<(), String> {
    let source = from.join(rel);
    let dest = target(to, rel)?;
    if std::fs::rename(&source, &dest).is_ok() {
        return Ok(());
    }
    copy_file(from, to, rel)?;
    for folder in dest.ancestors().skip(1).take_while(|f| f.starts_with(to)) {
        fsync_dir(folder);
    }
    std::fs::remove_file(&source).map_err(|e| format!("cannot remove {}: {e}", source.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matcher(rules: &[&str]) -> Matcher {
        Matcher::parse(&rules.iter().map(|s| s.to_string()).collect::<Vec<_>>()).unwrap()
    }

    #[test]
    fn rules_include_like_gitignore_excludes() {
        // (rules, included, left out)
        type Case = (
            &'static [&'static str],
            &'static [&'static str],
            &'static [&'static str],
        );
        let cases: &[Case] = &[
            (
                &["*.sav"],
                &["a.sav", "deep/er/b.sav"],
                &["a.sav.bak", "sav"],
            ),
            (&["/*.sav"], &["a.sav"], &["deep/b.sav"]),
            (
                &["Saves/"],
                &["Saves/1.dat", "x/Saves/y/2.dat"],
                &["Saves", "saves/1.dat"],
            ),
            (&["Saves"], &["Saves", "Saves/1.dat"], &["MySaves/1.dat"]),
            (&["/Saves/"], &["Saves/1.dat"], &["x/Saves/1.dat"]),
            (
                &["data/slot?.bin"],
                &["data/slot1.bin"],
                &["data/slot10.bin", "x/data/slot1.bin"],
            ),
            (
                &["data/**/*.bin"],
                &["data/a.bin", "data/x/y/a.bin"],
                &["a.bin", "data/a.txt"],
            ),
            (&["data/**"], &["data/a", "data/x/b"], &["data", "x"]),
            (
                &["**/end.sav"],
                &["end.sav", "a/b/end.sav"],
                &["a/bend.sav"],
            ),
            (&["slot[1-3].sav"], &["slot2.sav"], &["slot4.sav"]),
            (&["slot[!1-3].sav"], &["slot4.sav"], &["slot1.sav"]),
            (&["*"], &["a", ".hidden", "x/y"], &[]),
            (&["**"], &["a", "x/y"], &[]),
            (&["a/**/**"], &["a/b", "a/b/c"], &["a"]),
            (&["[]x].sav"], &["].sav", "x.sav"], &["a.sav"]),
            (
                &["[z-ab].sav", "[x"],
                &["b.sav", "[x"],
                &["a.sav", "z.sav", "x"],
            ),
            // `!` takes out again, and the last rule wins.
            (
                &[
                    "# everything but the settings",
                    "",
                    "*",
                    "!settings.*",
                    "!logs/",
                ],
                &["a.sav", "x/b.sav"],
                &[
                    "settings.ini",
                    "x/settings.cfg",
                    "logs/today.txt",
                    "x/logs/y/z",
                ],
            ),
            (
                &["Saves/**", "!Saves/logs/", "Saves/logs/keep.sav"],
                &["Saves/logs/keep.sav", "Saves/a"],
                &["Saves/logs/b"],
            ),
            (
                &["Burnout 3*.ps2"],
                &["Burnout 3 - Takedown.ps2"],
                &["Burnout 2.ps2"],
            ),
        ];
        for (rules, included, left_out) in cases {
            let m = matcher(rules);
            for p in *included {
                assert!(m.matches(p), "{rules:?} includes {p}");
            }
            for p in *left_out {
                assert!(!m.matches(p), "{rules:?} leaves out {p}");
            }
        }
    }

    // Took minutes when every way to spread the folders over the `**` was tried.
    #[test]
    fn any_rule_is_quick() {
        let started = std::time::Instant::now();
        let deep = ["a"; 40].join("/");
        assert!(!matcher(&[&format!("{}b", "**/".repeat(12))]).matches(&deep));
        assert!(matcher(&[&format!("{}a", "**/a/".repeat(12))]).matches(&deep));
        assert!(!matcher(&[&format!("{}*b", "*a".repeat(200))]).matches(&"a".repeat(255)));
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
    }

    #[test]
    fn unusable_rules_are_refused() {
        for bad in [
            "../x",
            "a/../b",
            "a//b",
            "/",
            "~/x",
            "C:\\Saves",
            "{prefix}/x",
            "!",
        ] {
            assert!(Matcher::parse(&[bad.into()]).is_err(), "{bad}");
        }
        assert!(Matcher::parse(&[]).is_err());
        assert!(Matcher::parse(&["!a".into(), "# b".into()]).is_err());
        for bad in [
            "",
            "/",
            "a/../b",
            "../x",
            "{cards}/x",
            "~other/x",
            "{prefix}x",
            "a\\b",
        ] {
            assert!(split_folder(bad).is_err(), "{bad}");
        }
        for ok in [
            ".",
            "data",
            "~",
            "~/.local/share/X",
            "/mnt/x",
            "{prefix}/drive_c",
            "{memoryCards}",
        ] {
            assert!(split_folder(ok).is_ok(), "{ok}");
        }
    }

    #[test]
    fn folders_resolve_per_launch_option() {
        let rules = |folder: &str| SaveRules {
            folder: folder.into(),
            files: vec!["*".into()],
        };
        let mut runners = RunnersConfig::default();
        runners.proton.prefix_root = "/prefixes".into();
        let proton = Launcher::Proton {
            exe: "/g/Game.exe".into(),
            prefix: None,
            extra_env: Default::default(),
            extra_args: None,
        };
        let ps2 = Launcher::Pcsx2 {
            iso_path: "/g/x.iso".into(),
            extra_args: None,
            memory_cards: None,
        };
        let go = |folder: &str, launcher: &Launcher| {
            resolve_folder(
                &rules(folder),
                Path::new("/games/g"),
                launcher,
                &runners,
                matches!(launcher, Launcher::Pcsx2 { .. }).then_some(Path::new("/cards")),
            )
            .unwrap()
        };
        assert_eq!(go("data/./saves", &ps2), Some("/games/g/data/saves".into()));
        assert_eq!(go("/mnt/x", &ps2), Some("/mnt/x".into()));
        assert_eq!(go("{memoryCards}", &ps2), Some("/cards/".into()));
        assert_eq!(go("{memoryCards}", &proton), None);
        assert_eq!(go("{prefix}", &ps2), None);
        assert_eq!(
            go("{prefix}/drive_c/users", &proton),
            Some("/prefixes/Game.exe/pfx/drive_c/users".into())
        );
    }

    #[test]
    fn scans_stay_inside_and_off_the_launchers_own_files() {
        let tmp = tempfile::TempDir::new().unwrap();
        let root = tmp.path();
        let write = |rel: &str| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, rel).unwrap();
        };
        for f in [
            "app/remote/player.json",
            "app/games/g/manifest.yaml",
            "app/games/g/game.bin",
            "app/games/g/save.dat",
            "app/games/other/save.dat",
            "app/games/g/presets/all/save.dat",
            "elsewhere/a.sav",
        ] {
            write(f);
        }
        std::os::unix::fs::symlink(root.join("elsewhere"), root.join("app/games/g/link")).unwrap();
        let package = root.join("app/games/g");
        let launcher = Launcher::Executable {
            path: package.join("game.bin").to_string_lossy().into_owned(),
            args: vec![],
            working_dir: None,
        };
        let limits = OffLimits::new(
            &root.join("app"),
            &package,
            &launcher,
            &[package.join("presets/all")],
        );
        let all = matcher(&["*"]);
        assert_eq!(scan(&package, &all, &limits).unwrap(), ["save.dat"]);
        assert_eq!(scan(root, &all, &limits).unwrap(), ["elsewhere/a.sav"]);
        assert!(scan(&root.join("missing"), &all, &limits)
            .unwrap()
            .is_empty());
        // Writing through the link is refused as well.
        write("src/link/a.sav");
        assert!(copy_file(&root.join("src"), &package, "link/a.sav").is_err());
    }

    // A memory card can be one file or a folder of files, and after a session
    // only the files are gone.
    #[test]
    fn a_file_takes_the_place_of_a_folder_without_files() {
        let tmp = tempfile::TempDir::new().unwrap();
        let (from, to) = (tmp.path().join("from"), tmp.path().join("to"));
        std::fs::create_dir_all(&from).unwrap();
        type Place = fn(&Path, &Path, &str) -> Result<(), String>;
        for place in [link_file as Place, copy_file, move_file] {
            std::fs::write(from.join("Game.ps2"), "a card").unwrap();
            std::fs::create_dir_all(to.join("Game.ps2/BESLES-1/empty")).unwrap();
            place(&from, &to, "Game.ps2").unwrap();
            assert_eq!(std::fs::read(to.join("Game.ps2")).unwrap(), b"a card");
            std::fs::remove_file(to.join("Game.ps2")).unwrap();
        }

        // Nothing with a file in it, and nothing a link leads to.
        std::fs::write(from.join("Game.ps2"), "a card").unwrap();
        std::fs::create_dir_all(to.join("Game.ps2/empty")).unwrap();
        std::fs::write(to.join("Game.ps2/notes.txt"), "kept").unwrap();
        assert!(copy_file(&from, &to, "Game.ps2").is_err());
        assert!(to.join("Game.ps2/notes.txt").exists() && to.join("Game.ps2/empty").exists());
        std::fs::remove_dir_all(to.join("Game.ps2")).unwrap();
        std::fs::create_dir_all(tmp.path().join("elsewhere/empty")).unwrap();
        std::os::unix::fs::symlink(tmp.path().join("elsewhere"), to.join("Game.ps2")).unwrap();
        assert!(copy_file(&from, &to, "Game.ps2").is_err());
        assert!(tmp.path().join("elsewhere/empty").exists());
    }

    #[test]
    fn a_file_that_is_copied_is_whole_or_not_there() {
        let to = tempfile::TempDir::new().unwrap();
        // Another file system, and reading from the start of it fails.
        let proc = Path::new("/proc/self");
        type Place = fn(&Path, &Path, &str) -> Result<(), String>;
        for place in [copy_file as Place, move_file] {
            place(proc, to.path(), "mem").unwrap_err();
            assert_eq!(std::fs::read_dir(to.path()).unwrap().count(), 0);
        }
        std::fs::write(to.path().join("mem"), "the last whole one").unwrap();
        for place in [copy_file as Place, move_file] {
            place(proc, to.path(), "mem").unwrap_err();
            let left = std::fs::read(to.path().join("mem")).unwrap();
            assert_eq!(left, b"the last whole one");
        }
    }

    #[test]
    fn files_move_to_another_file_system() {
        let Ok(from) = tempfile::TempDir::new_in("/dev/shm") else {
            return;
        };
        let to = tempfile::TempDir::new().unwrap();
        let source = from.path().join("a.sav");
        std::fs::write(&source, "progress").unwrap();
        let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        std::fs::File::open(&source)
            .unwrap()
            .set_modified(time)
            .unwrap();
        // Some games write-protect their saves.
        std::fs::set_permissions(&source, std::os::unix::fs::PermissionsExt::from_mode(0o444))
            .unwrap();
        move_file(from.path(), to.path(), "a.sav").unwrap();
        assert!(!source.exists());
        let moved = to.path().join("a.sav");
        assert_eq!(std::fs::read(&moved).unwrap(), b"progress");
        assert_eq!(std::fs::metadata(&moved).unwrap().modified().unwrap(), time);
        assert_eq!(std::fs::read_dir(to.path()).unwrap().count(), 1);
    }

    #[test]
    fn links_are_found_wherever_the_game_moved_them() {
        let dir = tempfile::TempDir::new().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let copy = root.join("elsewhere");
        let link = |rel: &str| {
            let path = root.join("home").join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(copy.join("a.sav"), path).unwrap();
        };
        link("Neon/Saves/a.sav");
        link("Neon/Backup/a.sav");
        let find = |folder: &str, rule: &str| {
            let limits = OffLimits {
                folders: vec![root.join("home/.ssh")],
                ..OffLimits::default()
            };
            links_into(&root.join(folder), &matcher(&[rule]), &limits, &copy).unwrap()
        };
        assert_eq!(
            find("home/Neon", "Saves/*.sav"),
            ["Backup/a.sav", "Saves/a.sav"]
        );
        // Everybody's folder: only where the rules lead.
        assert_eq!(find("home", "Neon/Saves/*.sav"), ["Neon/Saves/a.sav"]);

        // One that is too full to look through.
        let first = root.join("home/Neon/Cache/0");
        std::fs::create_dir(first.parent().unwrap()).unwrap();
        std::fs::write(&first, "").unwrap();
        for i in 1..=MAX_SCANNED {
            std::fs::hard_link(&first, first.with_file_name(i.to_string())).unwrap();
        }
        assert_eq!(find("home/Neon", "Saves/*.sav"), ["Saves/a.sav"]);
    }

    #[test]
    fn what_no_save_can_hold_is_told_apart() {
        use std::os::unix::ffi::OsStrExt;
        let dir = tempfile::TempDir::new().unwrap();
        let root = dir.path();
        std::fs::create_dir(root.join("Saves")).unwrap();
        for name in [&b"a.sav"[..], b"b\\c.sav", b"d\xff.sav", b"e\\f.txt"] {
            let name = std::ffi::OsStr::from_bytes(name);
            std::fs::write(root.join("Saves").join(name), "").unwrap();
        }
        std::os::unix::fs::symlink("a.sav", root.join("Saves/latest.sav")).unwrap();
        let (files, left_out) =
            scan_all(root, &matcher(&["Saves/*.sav"]), &OffLimits::default()).unwrap();
        assert_eq!(files, ["Saves/a.sav"]);
        assert_eq!(
            left_out,
            ["Saves/b\\c.sav", "Saves/d\u{fffd}.sav", "Saves/latest.sav"]
        );
    }

    #[test]
    fn narrow_rules_dont_walk_the_whole_folder() {
        let m = matcher(&[".config/Game/**", ".local/share/Game/*.sav"]);
        assert!(m.reaches_into(&[".config"]));
        assert!(m.reaches_into(&[".config", "Game", "deep"]));
        assert!(!m.reaches_into(&[".config", "Other"]));
        assert!(!m.reaches_into(&["Music"]));
    }
}
