# Setting up PCSX2 and DuckStation

How to prepare the two emulators on a cabinet so that a PlayStation game starts from the carousel, plays with the controller, and returns to SideLauncher when it ends. SideLauncher only starts the emulator with a disc image; BIOS, controllers and graphics are set in the emulator itself, once per cabinet.

Checked with PCSX2 2.8.2 and DuckStation 0.1-11443 (AppImages). Menu names can differ slightly in other versions.

- [The short version](#the-short-version)
- [1. Install the AppImages](#1-install-the-appimages)
- [2. Get the BIOS files](#2-get-the-bios-files)
- [3. Set up PCSX2](#3-set-up-pcsx2-playstation-2)
- [4. Set up DuckStation](#4-set-up-duckstation-playstation-1)
- [5. Point SideLauncher at them](#5-point-sidelauncher-at-them)
- [6. Memory cards and player saves](#6-memory-cards-and-player-saves)
- [7. Add a game and test it](#7-add-a-game-and-test-it)
- [Troubleshooting](#troubleshooting)

## The short version

| | PCSX2 | DuckStation |
|---|---|---|
| Program | `~/.local/bin/PCSX2.AppImage` | `~/.local/bin/DuckStation.AppImage` |
| Arguments | `-batch -fullscreen` (**not** the built-in default, see [step 5](#5-point-sidelauncher-at-them)) | `-batch -fullscreen` (the default) |
| Settings file | `~/.config/PCSX2/inis/PCSX2.ini` | `~/.local/share/duckstation/settings.ini` |
| BIOS | from a PS2 | from a PS1 (or PS2) |
| Update check at startup | off | **off**, or its window covers the game |
| Guide button | remove it from *Analog* | remove it from *Analog* |
| Controller hotkeys | none | none |

Two rules for everything below:

- **Work as the cabinet's user** (the account that logs in automatically). The settings are stored per user.
- **Do it before the kiosk lockdown**, or run `setup-machine.sh` with `--keep-shell` until you are done: without the Plasma panel there is no easy way to open the emulators' windows. You need a mouse and keyboard.

## 1. Install the AppImages

`scripts/setup-machine.sh` offers both in step 5 and writes their paths to `config.yaml` ([machine-setup.md](machine-setup.md)). By hand:

1. Download PCSX2 (*Linux AppImage*) from [pcsx2.net](https://pcsx2.net) and DuckStation (`DuckStation-x64.AppImage`) from [its releases page](https://github.com/stenzek/duckstation/releases).
2. Put them in place, under names without a version number so that an update doesn't change the path:

   ```bash
   mkdir -p ~/.local/bin
   mv ~/Downloads/pcsx2-*.AppImage ~/.local/bin/PCSX2.AppImage
   mv ~/Downloads/DuckStation-x64.AppImage ~/.local/bin/DuckStation.AppImage
   chmod +x ~/.local/bin/PCSX2.AppImage ~/.local/bin/DuckStation.AppImage
   ```

Both need a CPU with SSE4.1 (DuckStation also has an SSE2 build) and libfuse2. For demanding PS2 games PCSX2 recommends AVX2.

> **Licence:** DuckStation is CC BY-NC-ND 4.0, which excludes commercial use. Check that before running it in a paying venue. PCSX2 is GPL-3.0.

**Don't use the Flatpaks on a cabinet.** Their sandbox cannot see the game packages or the players' saves without extra permissions, and SideLauncher ends up tracking the sandbox's wrapper process instead of the emulator, so the in-game menu doesn't pause the game.

## 2. Get the BIOS files

Neither emulator plays games without a BIOS. It is copyrighted: dump it from a console you own ([PCSX2's instructions](https://pcsx2.net/docs/setup/bios)), and never put it in a game package or this repository.

| | Put it in | Good to know |
|---|---|---|
| PS2 | `~/.config/PCSX2/bios/` | Keep the files that were dumped along with it (`.rom1`, `.nvm`, …) next to the `.bin`. The folder must be writable. |
| PS1 | `~/.local/share/duckstation/bios/` | Add one per region you have games for (Europe, America, Japan). |

The folders exist after the emulator's first start. Use them rather than `Downloads` or a USB stick: a BIOS that moves away means no game starts.

## 3. Set up PCSX2 (PlayStation 2)

Start it once without a game: `~/.local/bin/PCSX2.AppImage`.

1. **Setup wizard.** Choose the language, and turn **Enable Automatic Updates** off. Select your BIOS in the list. Skip the game folders, SideLauncher passes the disc itself. Connect the controller before the controller page and pick it under **Automatic Mapping**.
2. **Controller**, *Settings → Controllers*:
   - Under *Controller Port 1*, type **DualShock 2**. The other controllers are set up by the script, see [Up to four controllers](#up-to-four-controllers).
   - **Remove the binding of *Analog*** (right-click it). Automatic mapping puts it on the Guide / Xbox / PS button, the button that opens SideLauncher's menu. Left in place, opening the menu can also switch the analog sticks off in the game.
   - *Hotkeys*: leave them on the keyboard. A controller button on *Open Pause Menu* would give guests PCSX2's menu with all its settings.
3. **Graphics**, *Settings → Graphics*: leave the renderer on *Automatic* and raise the *Internal Resolution* until the most demanding game no longer runs at full speed, then go one step back. 3x is about 1080p.
4. **Interface**, *Settings → Interface*: turn **Confirm Shutdown** off and leave the pause on focus loss off. SideLauncher pauses the game itself.
5. **Format the memory card.** A new PS2 card is *unformatted*, and games greet every player with a warning about it. Start a game, let it format the card in slot 1 and save once. *Settings → Memory Cards* shows the cards.
6. Close PCSX2.

A setting that only one game needs (a different resolution, a widescreen patch) goes into that game's own properties in PCSX2: right-click the game in the list → *Properties*. Add the package's folder as a game directory for that. These settings also apply when SideLauncher starts the same disc.

### Up to four controllers

A PS2 has two controller ports. Games for three or four players need a *multitap*, an adapter with four ports of its own, which PCSX2 emulates. Once the first controller is mapped and PCSX2 is closed, `scripts/setup-machine.sh` (step 5) sets it up for all games:

| Controller | PCSX2's pads | Used by |
|---|---|---|
| 1 | `[Pad1]` | every game |
| 2 | `[Pad2]` and `[Pad3]` | two-player games read `[Pad2]` (port 2), games with multitap support `[Pad3]` |
| 3, 4 | `[Pad4]`, `[Pad5]` | games with multitap support |

Controllers 2 to 4 get the mapping of the first one, without *Analog* and keyboard keys. A mapping that controller 2 already has on port 2 stays.

**A game where controller 2 is two players at once** reads port 2 along with the multitap. It needs the input profile `Multitap` (`~/.config/PCSX2/inputprofiles/Multitap.ini`, also written by the script), which has nothing in port 2. The script selects it for *The Simpsons: Hit & Run* (`SLES-51897`, CRC `73E68475`). For another game or another version of the disc, create `~/.config/PCSX2/gamesettings/<serial>_<CRC>.ini`, or add its name to `PCSX2_MULTITAP_ONLY` in the script. PCSX2 writes serial and CRC to its log when the game starts.

```ini
[EmuCore]
InputProfileName = Multitap
```

After changing the mapping of the first controller, run the script again: the others and the profile are copies of it.

## 4. Set up DuckStation (PlayStation 1)

Start it once without a game: `~/.local/bin/DuckStation.AppImage`.

1. **Setup wizard.** On the first page, turn **Enable Automatic Updates** off. This one matters: otherwise the *Update Available* window opens over a guest's game. Select the BIOS per region, skip the game folders, and map the controller under **Automatic Mapping**.
2. **Desktop shortcut question.** The AppImage asks whether to create a launcher shortcut, and **asks again at every start until the shortcut exists**, before the game appears. Answer *Yes* once and confirm.
3. **Controller**, *Settings → Controllers*: *Controller Port 1*, type **Analog Controller**. **Remove the binding of *Analog*** (right-click), for the same reason as in PCSX2, and leave the hotkeys on the keyboard. A few early games only understand the *Digital Controller*; set that in the game's own properties.
4. **Graphics**, *Settings → Graphics*: *Automatic* renderer, internal resolution 5x for 1080p.
5. **Interface**, *Settings → Interface*: turn **Confirm Game Close** off, and the pause on focus loss too.
6. **Memory cards**, *Settings → Memory Cards*: use **Separate Card Per Game (Title)** for slot 1. Every game then has a card of its own, and a game over several discs keeps the same one.
7. Close DuckStation, **then start it once more**. If any window other than DuckStation's own opens, deal with it now: a guest without a mouse can't.

## 5. Point SideLauncher at them

In `~/.local/share/bar.side-quest.launcher/config.yaml`, or on the station's *Config* tab when the cabinet is managed by the SideQuest platform:

```yaml
runners:
  pcsx2:
    appImage: ~/.local/bin/PCSX2.AppImage
    defaultArgs:
      - "-batch"
      - "-fullscreen"
  duckstation:
    appImage: ~/.local/bin/DuckStation.AppImage
    defaultArgs:
      - "-batch"
      - "-fullscreen"
```

Restart SideLauncher afterwards.

**Set PCSX2's `defaultArgs` explicitly.** Without them SideLauncher uses `-bigpicture -fullscreen`, and PCSX2 stays open when a game is closed from inside PCSX2: the player lands in its Big Picture menu, with the settings, and SideLauncher believes the game is still running. With `-batch` PCSX2 exits together with the game. (*Close Game* in SideLauncher's own menu works with either.)

`extraArgs` in a game's manifest **replaces** `defaultArgs`, so a game that needs its own arguments has to repeat these two. The setup script writes only the paths: DuckStation's default arguments are the two above, PCSX2's have to be added.

### The settings files

SideLauncher changes one line in the emulator's settings file, the memory-card folder, when a game uses preset or personal cards, and puts it back afterwards. It expects the files where the table [at the top](#the-short-version) says. Check that they exist:

```bash
ls ~/.config/PCSX2/inis/PCSX2.ini ~/.local/share/duckstation/settings.ini
```

If one is elsewhere, set `settingsIni` for that runner. DuckStation, for example, uses `$XDG_CONFIG_HOME/duckstation/` when that variable is set. If the file is missing, games with preset or personal cards refuse to start.

## 6. Memory cards and player saves

Nothing to do for the basics: everyone shares the cabinet's cards. What else a game can do is set in its manifest, see [Memory cards](game-packages.md#memory-cards) and [Saved progression](game-packages.md#saved-progression-saves).

| The game uses | The emulator must |
|---|---|
| nothing special | have a formatted card in slot 1 |
| `memoryCards: <folder>` (preset) | look for the same file names as in that folder, e.g. `Mcd001.ps2` |
| `personal-save` | nothing more; PS2 games format the player's new card on first use |
| `saves` with `folder: "{memoryCards}"` | give the game **a card of its own**, named as in the manifest's `files` |

For the last one, DuckStation's *Separate Card Per Game (Title)* is enough. PCSX2 puts all games on the same card unless told otherwise: create a card under *Settings → Memory Cards*, named after the game, and select it for slot 1 in the game's own *Properties → Memory Cards*. With one card for all games, a player's save would carry every other game along.

`scripts/setup-machine.sh` sets these for you (step 5, once the emulators' setup wizards ran):

```ini
# PCSX2.ini
[MemoryCards]
Slot1_Enable = true
Slot1_Filename = Mcd001.ps2
Slot2_Enable = false
Slot2_Filename = Mcd002.ps2

# DuckStation settings.ini
[MemoryCards]
Card1Type = PerGameTitle
Card2Type = None
UsePlaylistTitle = true
```

Leave `[Folders] MemoryCards` (PCSX2) and `Directory` (DuckStation) as they are: SideLauncher points them at a preset or a player's save for a launch and puts them back afterwards.

**Don't rename or move the card folder** while SideLauncher is running a game.

**Save states** are not saves: they stay on the cabinet, belong to nobody, and can break with an emulator update. Keep their hotkeys off the controller.

## 7. Add a game and test it

A package with the disc image next to its manifest, `games/<id>/`:

```yaml
launchers:
  - type: pcsx2              # or: duckstation
    isoPath: mygame.iso
```

- **PS2:** `.iso` or `.chd`. PCSX2 doesn't open `.cue` files.
- **PS1:** `.chd`, or `.cue` with its `.bin` files. Point `isoPath` at the **`.cue`**, not the `.bin`, or games with CD music play without it.

The rest of the manifest is in [game-packages.md](game-packages.md). Test each emulator with one game, using only the controller:

1. Start it from the carousel. It opens full-screen, with no window or question in front.
2. Sticks, buttons and vibration work.
3. Press Guide: the game freezes and SideLauncher's menu appears. *Resume* continues, and **the sticks still work**.
4. Save in the game and wait until it says it is done. *Close Game* returns to the carousel.
5. Start it again: the save is there.
6. Reboot the cabinet and start it once more.

> *Close Game* ends the emulator at once, like pulling the plug. A save that is still being written is lost, so tell players to wait for the game's own message.

### Updating

With the update checks off, emulators only change when you do it: replace the AppImage under the same name, start it once by hand, click through anything new, and repeat the test above.

## Troubleshooting

First look at the log, `~/.local/share/bar.side-quest.launcher/sidequest-launcher-<timestamp>.log`: it holds the exact command and what the emulator printed. Running that command in a terminal, as the cabinet's user, usually shows the problem.

| Problem | Likely cause |
|---|---|
| Nothing starts, "Failed to launch" | Wrong `appImage` path, or the file isn't executable (`chmod +x`). |
| AppImage or FUSE error in the log | libfuse2 is missing ([packages](getting-started.md#runtime-packages)). |
| A setup wizard appears | The emulator was set up as another user, or its settings are in another folder ([settings files](#the-settings-files)). |
| BIOS message | No BIOS in the folder, or (DuckStation) none for the game's region. |
| A question or update window covers the game | Shortcut question or update check: [step 4](#4-set-up-duckstation-playstation-1), points 1 and 2. |
| The game ends but PCSX2's menu stays | `-batch` is missing from `defaultArgs`, or from the game's `extraArgs`. |
| Sticks dead after the Guide menu | Guide is still bound to *Analog*. |
| The controller does nothing | It was mapped as a different device. Map it again with only the cabinet's controllers connected. With two, check that player 1 is on port 1. |
| Controller 2 is two players at once, controller 4 can't join | The game needs the `Multitap` input profile: [Up to four controllers](#up-to-four-controllers). |
| The game keeps running behind the menu | A Flatpak or a wrapper script is configured instead of the AppImage. |
| "Memory card is unformatted" | [Step 3](#3-set-up-pcsx2-playstation-2), point 5. |
| "The preset … has no memory cards" | The `memoryCards` folder is empty, or the cards are in a subfolder of it. |
| A game with preset cards starts without the save | The file names don't match the emulator's card settings ([step 6](#6-memory-cards-and-player-saves)). |
