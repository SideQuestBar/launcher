// SPDX-License-Identifier: GPL-3.0-or-later
//! Which memory cards PCSX2 and DuckStation get for a launch.
//!
//! Every PCSX2 / DuckStation launch option runs on one of three kinds of
//! cards (`docs/game-packages.md`):
//!
//! - **shared** (the default): the emulator's own memory-card folder, what
//!   guests play and save on;
//! - **preset** (`memoryCards: <folder>`): the package's cards, copied into
//!   `<appdata>/memory-cards/preset/` before every launch and thrown away
//!   when the game ends;
//! - **personal** (`type: personal-save`): one of the signed-in player's
//!   slots, kept by [`crate::remote::saves`].
//!
//! Right before every emulator launch the emulator's memory-card folder
//! setting (PCSX2 `[Folders] MemoryCards`, DuckStation `[MemoryCards]
//! Directory`) is pointed at the folder of that launch. Its original value
//! is remembered in `<appdata>/memory-cards/emulator-guest.json` the first
//! time it is changed, and put back when the game ends and before every
//! shared launch - so a crash mid-session can never leave a preset or a
//! player's cards in place for the next guest. A station that only ever
//! runs shared launches never has the setting touched.

pub mod ini;

use crate::config::{expand_tilde, RunnersConfig};
use crate::remote::model::{
    io_err, read_json, remove_dir_all_if_exists, write_atomic, write_json_atomic,
};
use crate::types::{LaunchOption, Launcher, LauncherError};
use crate::util::lock_or_recover;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Personal slots per player and game.
pub const PERSONAL_SLOTS: u8 = 3;

const MAX_NAME_LEN: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Emulator {
    Pcsx2,
    DuckStation,
}

impl Emulator {
    pub fn as_str(self) -> &'static str {
        match self {
            Emulator::Pcsx2 => "pcsx2",
            Emulator::DuckStation => "duckstation",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "pcsx2" => Some(Emulator::Pcsx2),
            "duckstation" => Some(Emulator::DuckStation),
            _ => None,
        }
    }

    pub fn of(launcher: &Launcher) -> Option<Self> {
        match launcher {
            Launcher::Pcsx2 { .. } => Some(Emulator::Pcsx2),
            Launcher::DuckStation { .. } => Some(Emulator::DuckStation),
            _ => None,
        }
    }

    /// INI section and key of the memory-card folder.
    fn setting(self) -> (&'static str, &'static str) {
        match self {
            Emulator::Pcsx2 => ("Folders", "MemoryCards"),
            Emulator::DuckStation => ("MemoryCards", "Directory"),
        }
    }
}

/// The cards a launch option runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cards<'a> {
    Shared,
    Preset(&'a Path),
    Personal,
}

/// The emulator and cards of `option`; `None` for a non-emulator option.
pub fn cards_of(option: &LaunchOption) -> Option<(Emulator, Cards<'_>)> {
    let emulator = Emulator::of(&option.launcher)?;
    let cards = match &option.launcher {
        _ if option.personal_save => Cards::Personal,
        Launcher::Pcsx2 {
            memory_cards: Some(dir),
            ..
        }
        | Launcher::DuckStation {
            memory_cards: Some(dir),
            ..
        } => Cards::Preset(Path::new(dir)),
        _ => Cards::Shared,
    };
    Some((emulator, cards))
}

/// A memory-card file name: a plain file name, nothing that could leave the
/// folder, at most 128 bytes, no control characters. Exactly the platform's
/// `isValidSaveFileName` (shared/utils/package.ts in the web repo): a name
/// one side accepts and the other refuses would be a save that never uploads.
pub fn is_valid_card_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME_LEN
        && !name.starts_with('.')
        && !name.contains(['/', '\\'])
        && !name.chars().any(|c| c.is_ascii_control())
}

/// Original memory-card folder settings, by emulator; `None` = the key was
/// absent (the emulator's default).
type GuestValues = BTreeMap<String, Option<String>>;

pub struct MemoryCards {
    pcsx2_ini: PathBuf,
    duckstation_ini: PathBuf,
    /// `<appdata>`: a setting pointing inside it can only be a leftover of
    /// a preset or personal launch, never the emulator's own folder.
    app_data: PathBuf,
    dir: PathBuf,
    /// The emulator currently pointed away from its own folder.
    mounted: Mutex<Option<Emulator>>,
}

impl MemoryCards {
    pub fn new(app_data: &Path, runners: &RunnersConfig) -> Arc<Self> {
        Arc::new(Self {
            pcsx2_ini: PathBuf::from(expand_tilde(&runners.pcsx2.settings_ini)),
            duckstation_ini: PathBuf::from(expand_tilde(&runners.duckstation.settings_ini)),
            app_data: app_data.to_path_buf(),
            dir: app_data.join("memory-cards"),
            mounted: Mutex::new(None),
        })
    }

    fn ini_path(&self, emulator: Emulator) -> &Path {
        match emulator {
            Emulator::Pcsx2 => &self.pcsx2_ini,
            Emulator::DuckStation => &self.duckstation_ini,
        }
    }

    /// The memory-card folder `emulator` uses right now: its setting, or
    /// `memcards` by default, relative to the emulator's data folder.
    pub fn card_folder(&self, emulator: Emulator) -> Result<PathBuf, String> {
        let path = self.ini_path(emulator);
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
        };
        let (section, key) = emulator.setting();
        let value = ini::get_value(&text, section, key).filter(|v| !v.is_empty());
        let settings = path.parent().unwrap_or(Path::new("/"));
        // PCSX2 keeps its settings in `inis/` below the data folder.
        let data = match emulator {
            Emulator::Pcsx2 if settings.ends_with("inis") => settings.parent().unwrap_or(settings),
            _ => settings,
        };
        Ok(data.join(value.as_deref().unwrap_or("memcards")))
    }

    fn preset_dir(&self) -> PathBuf {
        self.dir.join("preset")
    }

    /// Points `emulator` at `target`, or back at its own folder for `None`.
    pub fn mount(&self, emulator: Emulator, target: Option<&Path>) -> Result<(), String> {
        let mut mounted = lock_or_recover(&self.mounted);
        point_emulator(
            self.ini_path(emulator),
            emulator,
            target,
            &self.dir.join("emulator-guest.json"),
            &self.app_data,
        )?;
        *mounted = target.map(|_| emulator);
        Ok(())
    }

    /// Copies the preset cards in `source` into a fresh scratch folder and
    /// points `emulator` at it.
    pub fn mount_preset(&self, emulator: Emulator, source: &Path) -> Result<(), String> {
        let scratch = self.preset_dir();
        copy_cards(source, &scratch)?;
        self.mount(emulator, Some(&scratch))
    }

    /// The game ended (or never started): the emulator gets its own folder
    /// back and a preset's copy is thrown away.
    pub fn release(&self) {
        let emulator = *lock_or_recover(&self.mounted);
        if let Some(emulator) = emulator {
            if let Err(e) = self.mount(emulator, None) {
                log::warn!("cannot restore the emulator's memory-card folder: {e}");
            }
        }
        if let Err(e) = remove_dir_all_if_exists(&self.preset_dir()) {
            log::warn!("cannot remove the preset memory cards: {e}");
        }
    }
}

/// Replaces the contents of `dest` with the memory-card files of `source`.
/// Subfolders, hidden files and symbolic links are not cards. A preset
/// without a single card is an error: the game would start on blank cards.
fn copy_cards(source: &Path, dest: &Path) -> Result<(), String> {
    let entries = std::fs::read_dir(source).map_err(|e| {
        format!(
            "the preset memory cards {} cannot be read: {e}",
            source.display()
        )
    })?;
    remove_dir_all_if_exists(dest).map_err(io_err("cannot clear", dest))?;
    std::fs::create_dir_all(dest).map_err(io_err("cannot create", dest))?;
    let mut copied = 0;
    for entry in entries {
        let entry = entry.map_err(io_err("cannot read", source))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_file = entry.file_type().is_ok_and(|t| t.is_file());
        if !is_file || !is_valid_card_name(&name) {
            continue;
        }
        let target = dest.join(&name);
        std::fs::copy(entry.path(), &target).map_err(io_err("cannot copy", &target))?;
        copied += 1;
    }
    if copied == 0 {
        return Err(format!(
            "the preset {} has no memory cards",
            source.display()
        ));
    }
    Ok(())
}

/// Sets `emulator`'s memory-card folder in `ini_path` to `target` or, for
/// `None`, back to the value recorded in `guest_json` the first time it was
/// changed. Missing settings file: an error when mounting (the cards can't
/// be used), nothing to do when restoring.
pub fn point_emulator(
    ini_path: &Path,
    emulator: Emulator,
    target: Option<&Path>,
    guest_json: &Path,
    ours: &Path,
) -> Result<(), String> {
    let text = match std::fs::read_to_string(ini_path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && target.is_none() => return Ok(()),
        Err(e) => {
            return Err(format!(
                "cannot read the {} settings {}: {e}",
                emulator.as_str(),
                ini_path.display()
            ))
        }
    };
    let (section, key) = emulator.setting();
    let current = ini::get_value(&text, section, key);
    let mut guest: GuestValues = read_json(guest_json)?.unwrap_or_default();
    let name = emulator.as_str().to_string();
    if !guest.contains_key(&name) {
        if target.is_none() {
            return Ok(());
        }
        // A value inside our own folder can only be a leftover; the
        // emulator's default is the safest guess for the guest folder then.
        let original = current.clone().filter(|v| !Path::new(v).starts_with(ours));
        guest.insert(name.clone(), original);
        write_json_atomic(guest_json, &guest).map_err(io_err("cannot write", guest_json))?;
    }
    let wanted = match target {
        Some(dir) => Some(dir.to_string_lossy().into_owned()),
        None => guest.get(&name).cloned().flatten(),
    };
    if current == wanted {
        return Ok(());
    }
    let updated = ini::set_value(&text, section, key, wanted.as_deref());
    write_atomic(ini_path, updated.as_bytes()).map_err(io_err("cannot write", ini_path))
}

// ── Launch hooks ────────────────────────────────────────────────────────────

fn memory_cards(app: &tauri::AppHandle) -> Option<Arc<MemoryCards>> {
    use tauri::Manager;
    app.try_state::<crate::AppState>()
        .map(|s| Arc::clone(&s.memory_cards))
}

/// Right before `game_id` is spawned with `option`: sets up its memory
/// cards. `slot` (1-based) picks the player's card for a personal-save
/// option. An error means: don't launch.
pub fn prepare_launch(
    app: &tauri::AppHandle,
    game_id: &str,
    option: &LaunchOption,
    slot: Option<u8>,
) -> Result<(), LauncherError> {
    if let Some(saves) = saves(app) {
        saves
            .settle_for(game_id, &save_folders(app, game_id, option))
            .map_err(LauncherError::SavesUnavailable)?;
    }
    let cards = cards_of(option);
    prepare_cards(app, game_id, cards, slot)?;
    if matches!(cards, None | Some((_, Cards::Shared))) {
        prepare_save_files(app, game_id, option)?;
    }
    Ok(())
}

fn saves(app: &tauri::AppHandle) -> Option<Arc<crate::remote::saves::Saves>> {
    use tauri::Manager;
    app.try_state::<crate::AppState>()
        .map(|s| Arc::clone(&s.saves))
}

/// Where a launch of `option` saves, as far as the launcher knows: the
/// emulator's own card folder and the folder of the manifest's `saves`.
fn save_folders(app: &tauri::AppHandle, game_id: &str, option: &LaunchOption) -> Vec<PathBuf> {
    use tauri::Manager;
    let Some(state) = app.try_state::<crate::AppState>() else {
        return Vec::new();
    };
    let cards = Emulator::of(&option.launcher).and_then(|e| state.memory_cards.card_folder(e).ok());
    let library = state.library.snapshot();
    let game = library.games.iter().find(|g| g.id == game_id);
    let folder = game.and_then(|g| g.saves.as_ref()).and_then(|rules| {
        crate::save_files::resolve_folder(
            rules,
            &state.games_dir.join(game_id),
            &option.launcher,
            &state.runners,
            cards.as_deref(),
        )
        .ok()
        .flatten()
    });
    cards.into_iter().chain(folder).collect()
}

/// Puts the save files in place the launch option asks for (`saves` in the
/// manifest, `save` / `preset` of the option). After [`prepare_cards`]:
/// `{memoryCards}` is the emulator's own folder then. Not for an option with
/// preset or personal memory cards, which runs on cards of its own.
fn prepare_save_files(
    app: &tauri::AppHandle,
    game_id: &str,
    option: &LaunchOption,
) -> Result<(), LauncherError> {
    use crate::remote::saves::{FileSource, FileTarget};
    use crate::save_files::{resolve_folder, OffLimits};
    use crate::types::SaveStart;
    use tauri::Manager;
    let Some(state) = app.try_state::<crate::AppState>() else {
        return Ok(());
    };
    let library = state.library.snapshot();
    let Some(game) = library.games.iter().find(|g| g.id == game_id) else {
        return Ok(());
    };
    let Some(rules) = game.saves.as_ref() else {
        return Ok(());
    };
    // A preview (crate::remote::mark_previews) keeps nobody's progress: it
    // runs like a guest's game, whoever is signed in.
    let players = crate::remote::players(app).filter(|_| !game.preview);
    let keeps = players.as_ref().is_some_and(|p| p.keeps_progress());
    let source = match &option.save {
        Some(SaveStart::Shared) => return Ok(()),
        Some(SaveStart::Preset(folder)) => FileSource::Preset(folder),
        // A preview keeps nothing (mark_previews makes it a plain preset).
        Some(SaveStart::Common { folder, .. }) if game.preview => FileSource::Preset(folder),
        Some(SaveStart::Common { folder, key }) => FileSource::Common {
            preset: folder,
            key,
        },
        Some(SaveStart::New) => FileSource::New,
        None | Some(SaveStart::Own) if keeps => FileSource::Own,
        Some(SaveStart::Own) if players.as_ref().is_some_and(|p| p.config().cloud_saves) => {
            return Err(LauncherError::SavesUnavailable(
                "sign in to continue your own save".into(),
            ))
        }
        None | Some(SaveStart::Own) => return Ok(()),
    };
    let package = state.games_dir.join(game_id);
    let cards = Emulator::of(&option.launcher)
        .map(|e| state.memory_cards.card_folder(e))
        .transpose()
        .map_err(LauncherError::SavesUnavailable)?;
    let root = resolve_folder(
        rules,
        &package,
        &option.launcher,
        &state.runners,
        cards.as_deref(),
    )
    .map_err(LauncherError::SavesUnavailable)?;
    let Some(root) = root else {
        let why = format!(
            "the save folder '{}' doesn't exist for this launch option",
            rules.folder
        );
        log::warn!("'{game_id}': {why}");
        // The option promised a certain start; without one the game just
        // runs on the station's files.
        return match option.save {
            None => Ok(()),
            Some(_) => Err(LauncherError::SavesUnavailable(why)),
        };
    };
    let presets: Vec<PathBuf> = game
        .launch_options
        .iter()
        .filter_map(|o| match &o.save {
            Some(SaveStart::Preset(folder) | SaveStart::Common { folder, .. }) => {
                Some(folder.clone())
            }
            _ => None,
        })
        .collect();
    let target = FileTarget {
        root,
        rules: rules.files.clone(),
        off_limits: OffLimits::new(&state.app_data_dir, &package, &option.launcher, &presets),
    };
    match players {
        Some(players) => players.prepare_files(game_id, target, source),
        None => state
            .saves
            .prepare_files(None, game_id, target, source)
            .map_err(|e| {
                log::warn!("not launching '{game_id}': {e}");
                LauncherError::SavesUnavailable(e)
            }),
    }
}

fn prepare_cards(
    app: &tauri::AppHandle,
    game_id: &str,
    cards: Option<(Emulator, Cards<'_>)>,
    slot: Option<u8>,
) -> Result<(), LauncherError> {
    let Some((emulator, cards)) = cards else {
        return Ok(());
    };
    let Some(mc) = memory_cards(app) else {
        return Ok(());
    };
    match cards {
        // Refused when the emulator can't be pointed back at the shared
        // cards: the game would start on the previous player's or a preset.
        Cards::Shared => mc.mount(emulator, None).map_err(|e| {
            log::warn!("not launching '{game_id}': cannot restore the shared memory cards: {e}");
            LauncherError::SavesUnavailable(format!("the shared memory cards can't be set up: {e}"))
        }),
        Cards::Preset(dir) => mc.mount_preset(emulator, dir).map_err(|e| {
            log::warn!("not launching '{game_id}': {e}");
            LauncherError::SavesUnavailable(e)
        }),
        Cards::Personal => {
            let slot = slot
                .filter(|s| (1..=PERSONAL_SLOTS).contains(s))
                .ok_or_else(|| LauncherError::SavesUnavailable("no save slot chosen".into()))?;
            let players = crate::remote::players(app).ok_or_else(|| {
                LauncherError::SavesUnavailable("player sign-in is not enabled".into())
            })?;
            players.prepare_personal(game_id, emulator, slot)
        }
    }
}

/// The launch [`prepare_launch`] ran for didn't happen.
pub fn launch_failed(app: &tauri::AppHandle) {
    if let Some(saves) = saves(app) {
        saves.abort();
    }
    if let Some(mc) = memory_cards(app) {
        mc.release();
    }
}

/// A game session ended (after the player's cards were read for upload).
pub fn on_session_end(app: &tauri::AppHandle, game_id: &str) {
    // Already done by the remote hook, unless remote management is off.
    if let Some(saves) = saves(app) {
        saves.finish(game_id);
    }
    if let Some(mc) = memory_cards(app) {
        mc.release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::sample_game;

    const PCSX2_INI: &str = "[UI]\nX = 1\n\n[Folders]\nBios = bios\nMemoryCards = memcards\n";

    struct Fixture {
        _dir: tempfile::TempDir,
        ini: PathBuf,
        guest: PathBuf,
        ours: PathBuf,
    }

    fn fixture(ini_text: Option<&str>) -> Fixture {
        let dir = tempfile::TempDir::new().unwrap();
        let ini = dir.path().join("PCSX2.ini");
        if let Some(t) = ini_text {
            std::fs::write(&ini, t).unwrap();
        }
        Fixture {
            ini,
            guest: dir.path().join("appdata/memory-cards/emulator-guest.json"),
            ours: dir.path().join("appdata"),
            _dir: dir,
        }
    }

    fn value(f: &Fixture) -> Option<String> {
        ini::get_value(
            &std::fs::read_to_string(&f.ini).unwrap(),
            "Folders",
            "MemoryCards",
        )
    }

    fn point(f: &Fixture, emulator: Emulator, target: Option<&Path>) -> Result<(), String> {
        point_emulator(&f.ini, emulator, target, &f.guest, &f.ours)
    }

    #[test]
    fn a_folder_is_mounted_and_the_guest_folder_restored() {
        let f = fixture(Some(PCSX2_INI));
        let card_dir = f.ours.join("remote/players/p1/saves/ico/1");
        point(&f, Emulator::Pcsx2, Some(&card_dir)).unwrap();
        assert_eq!(value(&f), Some(card_dir.to_string_lossy().into_owned()));
        // A second launch doesn't overwrite the remembered original.
        point(&f, Emulator::Pcsx2, Some(&card_dir)).unwrap();
        point(&f, Emulator::Pcsx2, None).unwrap();
        assert_eq!(value(&f).as_deref(), Some("memcards"));
        assert_eq!(std::fs::read_to_string(&f.ini).unwrap(), PCSX2_INI);
    }

    #[test]
    fn shared_launches_never_touch_an_untouched_emulator() {
        let f = fixture(Some(PCSX2_INI));
        point(&f, Emulator::Pcsx2, None).unwrap();
        assert!(!f.guest.exists());
        assert_eq!(std::fs::read_to_string(&f.ini).unwrap(), PCSX2_INI);
    }

    #[test]
    fn an_absent_key_is_removed_again_for_guests() {
        let f = fixture(Some("[Folders]\nBios = bios\n"));
        point(
            &f,
            Emulator::Pcsx2,
            Some(&f.ours.join("memory-cards/preset")),
        )
        .unwrap();
        assert!(value(&f).is_some());
        point(&f, Emulator::Pcsx2, None).unwrap();
        assert_eq!(value(&f), None);
    }

    #[test]
    fn a_leftover_folder_of_ours_is_not_taken_for_the_guest_folder() {
        let f = fixture(None);
        let leftover = f.ours.join("memory-cards/preset");
        std::fs::write(
            &f.ini,
            format!("[Folders]\nMemoryCards = {}\n", leftover.display()),
        )
        .unwrap();
        point(&f, Emulator::Pcsx2, Some(&f.ours.join("remote/players/p1"))).unwrap();
        point(&f, Emulator::Pcsx2, None).unwrap();
        assert_eq!(value(&f), None, "falls back to the emulator default");
    }

    #[test]
    fn a_missing_settings_file_blocks_mounting_only() {
        let f = fixture(None);
        assert!(point(&f, Emulator::Pcsx2, Some(&f.ours.join("x"))).is_err());
        point(&f, Emulator::Pcsx2, None).unwrap();
    }

    #[test]
    fn duckstation_uses_its_own_section_and_key() {
        let f = fixture(Some(
            "[MemoryCards]\nCard1Type = PerGameTitle\nDirectory = memcards\n",
        ));
        let card_dir = f.ours.join("memory-cards/preset");
        point(&f, Emulator::DuckStation, Some(&card_dir)).unwrap();
        let text = std::fs::read_to_string(&f.ini).unwrap();
        assert_eq!(
            ini::get_value(&text, "MemoryCards", "Directory"),
            Some(card_dir.to_string_lossy().into_owned())
        );
        assert!(text.contains("Card1Type = PerGameTitle"));
    }

    fn cards(app_data: &Path) -> Arc<MemoryCards> {
        let mut runners = RunnersConfig::default();
        runners.pcsx2.settings_ini = app_data.join("PCSX2.ini").to_string_lossy().into_owned();
        MemoryCards::new(app_data, &runners)
    }

    #[test]
    fn the_emulators_card_folder_is_found_from_its_settings() {
        let dir = tempfile::TempDir::new().unwrap();
        let inis = dir.path().join("PCSX2/inis");
        std::fs::create_dir_all(&inis).unwrap();
        let mut runners = RunnersConfig::default();
        runners.pcsx2.settings_ini = inis.join("PCSX2.ini").to_string_lossy().into_owned();
        runners.duckstation.settings_ini = dir
            .path()
            .join("duck/settings.ini")
            .to_string_lossy()
            .into_owned();
        let mc = MemoryCards::new(dir.path(), &runners);
        let folder = |e| mc.card_folder(e).unwrap();
        assert_eq!(folder(Emulator::Pcsx2), dir.path().join("PCSX2/memcards"));
        assert_eq!(
            folder(Emulator::DuckStation),
            dir.path().join("duck/memcards")
        );
        std::fs::write(
            inis.join("PCSX2.ini"),
            "[Folders]\nMemoryCards = /mnt/cards\n",
        )
        .unwrap();
        assert_eq!(folder(Emulator::Pcsx2), Path::new("/mnt/cards"));
    }

    #[test]
    fn a_preset_is_copied_fresh_for_every_launch_and_thrown_away() {
        let dir = tempfile::TempDir::new().unwrap();
        let app_data = dir.path().join("appdata");
        std::fs::create_dir_all(&app_data).unwrap();
        std::fs::write(app_data.join("PCSX2.ini"), PCSX2_INI).unwrap();
        let preset = dir.path().join("game/saves/complete");
        std::fs::create_dir_all(preset.join("folder-card")).unwrap();
        std::fs::write(preset.join("Mcd001.ps2"), b"100%").unwrap();
        std::fs::write(preset.join(".hidden"), b"x").unwrap();
        std::os::unix::fs::symlink("/etc/hostname", preset.join("link.ps2")).unwrap();

        let mc = cards(&app_data);
        mc.mount_preset(Emulator::Pcsx2, &preset).unwrap();
        let scratch = app_data.join("memory-cards/preset");
        let ini_text = std::fs::read_to_string(app_data.join("PCSX2.ini")).unwrap();
        assert_eq!(
            ini::get_value(&ini_text, "Folders", "MemoryCards"),
            Some(scratch.to_string_lossy().into_owned())
        );
        let mut names: Vec<_> = std::fs::read_dir(&scratch)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(names, ["Mcd001.ps2"]);

        // Progress made in the game is discarded on the next launch.
        std::fs::write(scratch.join("Mcd001.ps2"), b"played").unwrap();
        mc.mount_preset(Emulator::Pcsx2, &preset).unwrap();
        assert_eq!(std::fs::read(scratch.join("Mcd001.ps2")).unwrap(), b"100%");
        assert_eq!(std::fs::read(preset.join("Mcd001.ps2")).unwrap(), b"100%");

        mc.release();
        assert!(!scratch.exists());
        assert_eq!(
            std::fs::read_to_string(app_data.join("PCSX2.ini")).unwrap(),
            PCSX2_INI
        );
    }

    #[test]
    fn a_missing_or_empty_preset_refuses_the_launch() {
        let dir = tempfile::TempDir::new().unwrap();
        let app_data = dir.path().join("appdata");
        std::fs::create_dir_all(&app_data).unwrap();
        std::fs::write(app_data.join("PCSX2.ini"), PCSX2_INI).unwrap();
        let mc = cards(&app_data);
        assert!(mc
            .mount_preset(Emulator::Pcsx2, &dir.path().join("missing"))
            .is_err());
        let empty = dir.path().join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        let err = mc.mount_preset(Emulator::Pcsx2, &empty).unwrap_err();
        assert!(err.contains("no memory cards"), "{err}");
        assert_eq!(
            std::fs::read_to_string(app_data.join("PCSX2.ini")).unwrap(),
            PCSX2_INI,
            "not mounted"
        );
    }

    #[test]
    fn launch_options_map_to_their_cards() {
        let iso = |memory_cards: Option<&str>| Launcher::Pcsx2 {
            iso_path: "x".into(),
            extra_args: None,
            memory_cards: memory_cards.map(String::from),
        };
        let mut game = sample_game(
            "g",
            vec![
                iso(None),
                iso(Some("/g/saves/all")),
                iso(None),
                Launcher::Steam {
                    app_id: 1,
                    args: vec![],
                },
            ],
        );
        game.launch_options[2].personal_save = true;
        let opts = &game.launch_options;
        assert_eq!(cards_of(&opts[0]), Some((Emulator::Pcsx2, Cards::Shared)));
        assert_eq!(
            cards_of(&opts[1]),
            Some((Emulator::Pcsx2, Cards::Preset(Path::new("/g/saves/all"))))
        );
        assert_eq!(cards_of(&opts[2]), Some((Emulator::Pcsx2, Cards::Personal)));
        assert_eq!(cards_of(&opts[3]), None);
    }

    #[test]
    fn card_names_cannot_escape_their_folder() {
        for ok in ["Mcd001.ps2", "Crash Bandicoot_1.mcd"] {
            assert!(is_valid_card_name(ok), "{ok}");
        }
        for bad in [
            "", ".", "..", "../x", "a/b", ".hidden", "a\\b", "x\ny", "x\u{7f}", "a\0b",
        ] {
            assert!(!is_valid_card_name(bad), "{bad}");
        }
        assert!(!is_valid_card_name(&"x".repeat(129)));
        // Bytes, like the platform: 64 × "é" is 128 bytes.
        assert!(is_valid_card_name(&"é".repeat(64)));
        assert!(!is_valid_card_name(&"é".repeat(65)));
    }
}
