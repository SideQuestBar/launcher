# Game packages

This document describes how to package a game for **SideLauncher**, the full-screen,
controller-driven launcher that runs our arcade cabinets. If you are a game developer
and we asked you to "send us a package", this is everything you need: one folder (or
one `.zip`) containing your game's metadata, artwork and, optionally, the game itself.

Nothing else is needed on your side - no code, no SDK. The launcher reads the folder,
shows your game in its carousel and starts it when a player presses **A**. A small
command-line tool, [`side-launcher-cli`](#the-side-launcher-cli-tool), creates the folder for you, checks it
with the launcher's own rules and zips it.

- [At a glance](#at-a-glance)
- [Folder layout](#folder-layout)
- [Sending a package (zip rules)](#sending-a-package-zip-rules)
- [The game id](#the-game-id)
- [`manifest.yaml` reference](#manifestyaml-reference)
- [Launch options (`launchers`)](#launch-options-launchers)
  - [Memory cards](#memory-cards)
- [Saved progression (`saves`)](#saved-progression-saves)
  - [New game, shared game, presets](#new-game-shared-game-presets)
- [Images](#images)
- [`help.md`](#helpmd)
- [Controller layout (`controllerLayout`)](#controller-layout-controllerlayout)
- [Errors vs. warnings](#errors-vs-warnings)
- [Complete example](#complete-example)
- [The `side-launcher-cli` tool](#the-side-launcher-cli-tool)
- [Pre-submission checklist](#pre-submission-checklist)
- [For operators: validating and installing](#for-operators-validating-and-installing)

---

## At a glance

```text
my-game/                     ← folder name = game id
├── manifest.yaml            ← required: title, credits, how to launch
├── cover.jpg                ← square tile shown in the game carousel
├── background.jpg           ← 16:9 full-screen backdrop
├── logo.png                 ← optional transparent title art
├── help.md                  ← optional rules / controls page (Markdown)
├── help/                    ← optional images used by help.md (any name, any layout)
│   └── map.png
├── screenshots/
│   ├── 1.jpg
│   ├── 2.jpg
│   └── 3.jpg
├── launch/                  ← only useful with several launch options
│   ├── 1.jpg                ← tile for the 1st entry under `launchers`
│   └── 2.jpg                ← tile for the 2nd entry
└── bin/                     ← your game files, if you ship them (any layout)
    └── MyGame.x86_64
```

- Only `manifest.yaml` is mandatory, but a package without a cover looks broken in the
  carousel - always include `cover.jpg`.
- Images are **found by their file name**. You never reference them from the manifest.
- Everything else in the folder (your game's binaries, data files, licences, …) is
  ignored by the launcher unless a launch option points at it.

---

## Folder layout

| Path | Required | Purpose |
|---|---|---|
| `manifest.yaml` | **yes** | Game metadata and launch options. [Reference](#manifestyaml-reference). |
| `cover.jpg` | strongly recommended | Carousel tile. Without it a generic placeholder is shown. |
| `background.jpg` | recommended | Full-screen backdrop while your game is selected. |
| `logo.png` | optional | Title art shown instead of the plain-text title. |
| `screenshots/<n>.jpg` | recommended | Screenshot viewer (**X** button) and the attract-mode slideshow. |
| `launch/<n>.jpg` | optional | Picture for the *n*-th launch option. |
| `help.md` | optional | Game-specific help page (rules, tips, controls). May show images from the package. |
| `<folder>/` with memory cards | optional | A preset save for PS1 / PS2 games (`memoryCards`), e.g. `saves/complete/`. See [Memory cards](#memory-cards). |
| anything else | optional | Your game files. Point launch options at them with relative paths. |

The names above are **lower-case, exactly**: `Cover.JPG` or `Screenshots/` are not picked up
(the launcher logs a warning, and `check` reports them). Stations run on Linux, where names are
case-sensitive, and the platform and the CLI follow the same rule. The package folder - the game
id - should be lower-case too. Paths you write yourself - launch paths and images in `help.md` -
are case-sensitive.

---

## Sending a package (zip rules)

Zip the package in one of these two ways - both are accepted:

1. **Zip the folder itself** (recommended). The archive contains a single top-level
   folder, named after the [game id](#the-game-id), with `manifest.yaml` directly inside:

   ```text
   my-game.zip
   └── my-game/
       ├── manifest.yaml
       └── …
   ```

2. **Zip the folder's contents**. `manifest.yaml` is at the root of the archive. The
   archive's file name (without `.zip`) is then used as the game id, so name it
   accordingly (`my-game.zip`).

Rules:

- `manifest.yaml` must be at the package root - not two levels deep, not next to other
  games. One game per archive.
- Paths inside the archive must be relative. Archives with absolute paths or `..`
  components are rejected, as are symbolic links pointing outside the package.
- Junk that archivers add (`__MACOSX/`, `.DS_Store`, `Thumbs.db`) is ignored and removed.
- Make sure executables keep their executable bit (zip on Linux/macOS, or tell us which
  files need `chmod +x`).
- Don't include save games, logs or per-user settings.

---

## The game id

The game id is the **name of the package folder**. It identifies your game in the
launcher's configuration and in remote-control commands, so pick it once and keep it.

- Allowed characters: letters `A-Z a-z`, digits `0-9`, `-`, `_` and `.`
- Must start with a letter or a digit
- At most 64 characters
- Convention: lower-case words separated by hyphens - `super-firefighter`,
  `iron-slugs`, `thps4`

A folder whose name breaks these rules is skipped entirely.

---

## `manifest.yaml` reference

The manifest is a [YAML](https://yaml.org) file encoded as UTF-8, without a byte
order mark, at most 1 MiB (what an alias, `*name`, repeats counts every time). Keys
are case-sensitive, use `camelCase` and appear only once. Leave out an optional field
you don't need rather than leaving it blank. Minimal valid manifest:

```yaml
title: Celeste
developer: Maddy Makes Games
players: 1
releaseDate: 2018
launchers:
  - type: steam
    appId: 504230
```

### Fields

| Field | Type | Required | Notes |
|---|---|---|---|
| `title` | text | **yes** | Display name. Quote it if it contains `:` or starts with a special character (`"Overcooked! 2"`). |
| `developer` | text | **yes** | Shown as "Developed by …". Several studios: one string, e.g. `"Studio A & Studio B"`. |
| `publisher` | text | no | Shown as "… published by …". Omit if it's the developer. |
| `players` | text or number | **yes** | Free text: `1`, `"1-4"`, `"2+"`. Numbers are accepted and shown as-is. |
| `country` | text or list of text | no | Country of origin as [ISO 3166-1 alpha-2](https://en.wikipedia.org/wiki/ISO_3166-1_alpha-2) codes - `HU` or `[HU, AT]` for a co-production. Codes are shown as a localised country name with its flag; anything else is shown as plain text. |
| `releaseDate` | text or number | **yes** | Free text, usually the year: `2018`, `"Q3 2025"`, `"TBA"`. |
| `tags` | list of text | no | Genre chips, e.g. `[Platformer, Co-op, Pixel Art]`. 3-6 short tags read best. |
| `description` | text block or list | no | See [Description](#description). |
| `qrUrl` | text (URL) | no | Rendered as a QR code next to the description (store page, website, wishlist link). A QR code holds 2,953 bytes; a longer link isn't shown. |
| `qrLabel` | text | no | Caption above the QR code, e.g. `"Wishlist on Steam"`. |
| `launchers` | list | **yes** | One or more launch options, at least one. See [Launch options](#launch-options-launchers). `launcher` is accepted as an alias - use one or the other, not both. |
| `controllerLayout` | mapping | no | What each controller button does in your game. See [Controller layout](#controller-layout-controllerlayout). |
| `saves` | mapping | no | Which files are a player's progress, so it follows them from cabinet to cabinet. See [Saved progression](#saved-progression-saves). |

Unknown keys are ignored (with a warning), so a typo such as `relaseDate` will not make
the game disappear - but the field won't be shown either. Run the
[validator](#for-operators-validating-and-installing) to catch them.

> **YAML tips.** Quote any text that contains `: `, ` #`, or starts with `"`, `'`, `[`,
> `{`, `*`, `&`, `!`, `|`, `>`, `%`, `@` or a backtick. Quoting never hurts:
> `title: "PUNK"`.

### Description

Plain text, no HTML. Write it either as one block with paragraphs separated by an empty
line …

```yaml
description: |
  The first paragraph. Lines can be wrapped wherever you like - single line
  breaks inside a paragraph are joined with spaces.

  The second paragraph starts after an empty line.
```

… or as a list with one paragraph per entry:

```yaml
description:
  - "The first paragraph."
  - "The second paragraph."
```

The first paragraph is also used as the teaser in the attract-mode slideshow, so make
it count. Two or three short paragraphs are ideal; long text scrolls.

---

## Launch options (`launchers`)

`launchers` is a list. Each entry is one way of starting the game - most games have
exactly one. Use several when the same game can be started in different ways, e.g.
"Story mode" and "Arcade mode", or a 2-player and a 4-player build.

- **One entry**: pressing **A** on the cabinet starts the game straight away.
- A cabinet's category can offer only some of a game's entries (`launchOptions` in its
  configuration, or the category's settings on the SideQuest platform): the game in one tab, its
  challenges in another. They are named by their `id`, or by their position in this list for an
  entry without one: give your entries an `id` and you can reorder them freely.
- **A single entry**, or a tab that only offers one of them (a challenge): **A** starts it right
  away. Its `label` and `description` are shown above the game's own description.
- **Several entries**: pressing **A** (or **down**) opens a scrollable row of tiles, one per
  option, showing its picture (`launch/<n>.jpg`), `label` and `description`. The player
  picks with **left / right** and starts with **A**; **B** (or **up**) closes the row.

Every entry has these common fields plus the fields of its `type`:

| Field | Type | Required | Notes |
|---|---|---|---|
| `type` | text | **yes** | One of `executable`, `steam`, `pcsx2`, `duckstation`, `proton`, or [`personal-save`](#type-personal-save---the-players-own-memory-cards). |
| `id` | text | no | What a category's `launchOptions` (and MQTT `launch_game`) can name the option by, whatever its place: lower-case letters and digits, words joined by `-`, at most 40 characters, e.g. `alcatraz`. Unique within the game; a malformed or repeated one is ignored with a warning. The SideQuest platform sets one on every option. |
| `label` | text | when there are several options | Short name on the tile, e.g. `Story mode`. Falls back to "Option 1", "Option 2", … |
| `description` | text | when there are several options | One or two sentences explaining the option: under the row of tiles, on the main screen when it is the only one there, and in the in-game menu under *Started with*. |
| `save` | `own`, `new` or `shared` | no | Where progress starts, in a game with [`saves`](#saved-progression-saves). See [New game, shared game, presets](#new-game-shared-game-presets). |
| `preset` | text (folder) | no | Starts from the save in this folder of the package, instead of `save`. |
| `keepProgress` | `true` or `false` | no | With `preset`: keeps the progress as the game's **common save** of that preset, for the next player on every cabinet. Default `false`. See [New game, shared game, presets](#new-game-shared-game-presets). |
| `leaderboard` | text (id) | no | A SideQuest leaderboard shown next to this option. See [Leaderboards](#leaderboards). |
| `signIn` | `required`, `suggested` or `optional` | no | Whether a guest is asked to sign in before playing. Defaults to `suggested` with a `leaderboard`, `optional` otherwise. See [Asking players to sign in](#asking-players-to-sign-in). |
| `restartable` | `true` or `false` | no | The in-game menu has a **Restart game** entry. Default `false`. See [Restarting](#restarting). |

The *n*-th entry (counting from 1) uses `launch/<n>.jpg` as its picture.

### Leaderboards

`leaderboard` is the id of a leaderboard created on the game's **Leaderboards** tab of the
SideQuest platform (it gives the id to copy). On a station managed by the platform with player
sign-in, the launcher shows that leaderboard on the right of the screen while the option is
focused in the row of tiles (and, for the game's first option that has one, while the game is
selected), and in the in-game menu while the option is played. Today, this month, this year and all time (those the leaderboard has) take turns every
8 seconds, with a bar showing the time left; pressing the **right stick** shows the next one, and in
the row of tiles **LB / RB** go back and forth. The game itself
gets the id in `SIDEQUEST_LEADERBOARD`, next to a token for the platform's game API
(`SIDEQUEST_API_URL`, `SIDEQUEST_TOKEN`, `SIDEQUEST_USERNAME`, …) - see the platform's developer
guide. Those variables reach every game the launcher starts itself (`executable`, `proton`,
`pcsx2`, `duckstation`), not `steam` games: Steam starts those. Elsewhere the key is ignored, and a
malformed id only drops the leaderboard (with a warning).

### Asking players to sign in

On a cabinet with player sign-in, `signIn` says what happens when a guest (nobody signed in)
starts the option:

| `signIn` | A guest pressing **A** |
|---|---|
| `optional` | Plays straight away. The default without a `leaderboard`; not allowed with one (it counts as `suggested`, with a warning). |
| `suggested` | Gets the sign-in panel, saying why ("so your score goes on the leaderboard" for an option with one). **X** plays without signing in; the score isn't recorded. The default with a `leaderboard`. |
| `required` | Gets the sign-in panel, without the choice to play as a guest. **B** goes back. |

The game starts on its own as soon as the player has signed in. A signed-in player is never asked,
and on a cabinet without player sign-in the key is ignored: everyone plays. A launch requested over
MQTT doesn't ask either. A value the launcher doesn't know is ignored with a warning.

### Restarting

For a challenge or a short run, where a player who messed up wants to try again right away:

```yaml
launchers:
  - type: executable
    path: run-challenge.sh
    args: ["alcatraz"]
    label: Alcatraz
    restartable: true
```

While a game started with such an option runs, the in-game menu (**Guide** button) has a **Restart
game** entry right below *Resume game*. It closes the game and starts it again exactly the way it
was started: the same option and, for a `personal-save` option, the player's save. The
player is asked to confirm first, with *Cancel* pre-selected.

- The game is closed like with *Close Game*: what it hasn't saved is lost. It starts again once
  nothing of it is running any more, usually within a few seconds.
- Progress goes through the same steps as when a player closes the game and picks the option again:
  a `preset`, `memoryCards` or `save: new` start is fresh again, a player's own save continues from
  what the game last saved.
- All tries together are one session: in the menu's *This session* and in the statistics of the
  SideQuest platform, which also show how often the game was restarted and after how long.
- Any value but `true` or `false` is ignored with a warning.

### `type: executable` - a native Linux binary or script

| Field | Type | Required | Notes |
|---|---|---|---|
| `path` | text | **yes** | The program to run. See [Paths](#paths). |
| `args` | list of text | no | Command-line arguments, e.g. `["--fullscreen"]`. |
| `workingDir` | text | no | Working directory, inside the package. Defaults to the folder containing `path` when the program is shipped inside the package; otherwise the launcher's own working directory. |

The process is started directly (no shell), so shell syntax in `args` (`$VAR`, `~`,
pipes) is not interpreted. Use a small wrapper script if you need it.

A program that starts an emulator itself - a script that runs a challenge around a PlayStation
game, say - finds the cabinet's emulators in its environment: `SIDELAUNCHER_PCSX2` and
`SIDELAUNCHER_DUCKSTATION` (the program or AppImage), `SIDELAUNCHER_PCSX2_INI` and
`SIDELAUNCHER_DUCKSTATION_INI` (their settings files), as the cabinet's `runners` configure them.
Everything it starts must have ended when it exits, and ends with it when the player closes the game.

### `type: steam` - a game installed through Steam

| Field | Type | Required | Notes |
|---|---|---|---|
| `appId` | whole number | **yes** | The Steam app id, from the store URL: `store.steampowered.com/app/`**`504230`**`/…` |
| `args` | list of text | no | Launch parameters, e.g. `["-novid", "-windowed"]`, added after the launch options set for the game in Steam. |

Steam must be installed and logged in on the cabinet; the game must be installed. A game with
`args` is started with the `steam` command, which a Flatpak install of Steam doesn't provide.

### `type: pcsx2` - PlayStation 2 disc image

| Field | Type | Required | Notes |
|---|---|---|---|
| `isoPath` | text | **yes** | Disc image (`.iso`, `.chd`, …). See [Paths](#paths). |
| `extraArgs` | list of text | no | Replaces the cabinet's default PCSX2 arguments (normally `-bigpicture -fullscreen`). Omit to use the defaults. |
| `memoryCards` | text (folder) | no | A **preset**: folder in the package with the memory cards this option starts from (e.g. a 100 % save). See [Memory cards](#memory-cards). |

### `type: duckstation` - PlayStation 1 disc image

| Field | Type | Required | Notes |
|---|---|---|---|
| `isoPath` | text | **yes** | Disc image (`.bin`/`.cue`, `.chd`, …). See [Paths](#paths). |
| `extraArgs` | list of text | no | Replaces the cabinet's default DuckStation arguments (normally `-batch -fullscreen`). |
| `memoryCards` | text (folder) | no | A **preset**, as for `pcsx2`. |

### `type: personal-save` - the player's own memory cards

Only the common fields `id`, `label`, `description`, `leaderboard` (the first option's when unset), `signIn` and `restartable`. Starts the game exactly like its **first** `pcsx2` /
`duckstation` option (same disc and arguments, never that option's preset), but on one of
the signed-in player's own memory cards. See [Memory cards](#memory-cards). The `description` isn't
shown: the launcher says in its own words, in its own language, what is kept and where.

### Memory cards

Every `pcsx2` / `duckstation` option runs on one of three kinds of memory cards:

| Launch option | Memory cards |
|---|---|
| `pcsx2` / `duckstation` (default) | The cabinet's **shared** cards: everyone who picks this option plays and saves on the same cards. Nothing of it reaches a player's profile - unless the game has [`saves`](#saved-progression-saves), which swaps a signed-in player's own card in. |
| `pcsx2` / `duckstation` with `memoryCards: <folder>` | A **preset** shipped in the package, e.g. a save with everything unlocked. It is copied fresh before every launch and whatever the game saves is thrown away when it exits, so every player starts from the same point. |
| `personal-save` | The signed-in player's **own save** of this game, one per player, kept on the SideQuest platform so they can continue on any cabinet. The picker shows it before the game's other options, with when it was last saved ("No save yet" at first). Guests don't see it (unless it is all the game offers in that tab: then it asks them to sign in). Only on cabinets with player sign-in - elsewhere the option is hidden. |

A preset folder holds the memory-card files as the emulator names them in its
memory-card folder, e.g. `Mcd001.ps2` (and `Mcd002.ps2`) for PCSX2, or the
per-game card DuckStation creates (`<title>_1.mcd` with its default "separate card per
game" setting). Copy them from an emulator where you played to the point you want.
Subfolders and hidden files are ignored, and a preset without a single card makes the
launch fail rather than start on blank cards.

```yaml
launchers:
  - type: pcsx2
    label: Play
    description: Shared memory card - pick up where the last player stopped.
    isoPath: ico.iso
  - type: pcsx2
    label: Everything unlocked
    description: A save with every level open. Progress is not kept.
    isoPath: ico.iso
    memoryCards: saves/complete     # saves/complete/Mcd001.ps2
  - type: personal-save
    label: My save
```

A game has at most one `personal-save` option (others are ignored with a warning), and it
needs a `pcsx2` or `duckstation` option to borrow the disc from (without one it is ignored).

### `type: proton` - a Windows `.exe` through Proton

| Field | Type | Required | Notes |
|---|---|---|---|
| `exe` | text | **yes** | The Windows executable. See [Paths](#paths). The game runs with the `.exe`'s folder as working directory. |
| `prefix` | text | no | Wine prefix directory. Defaults to a per-game prefix managed by the cabinet - leave it out. |
| `extraEnv` | mapping | no | Extra environment variables, e.g. `{ DXVK_HUD: "fps" }`. Only graphics / compatibility variables are honoured: names starting with `DXVK_`, `VKD3D_`, `VK_`, `PROTON_`, `PROTONFIXES_`, `WINE`, `STEAM_`, `MANGOHUD`, `SDL_`, `RADV_`, `MESA_`, `__GL`, `__NV_`, `GAMEMODE` or `GAMESCOPE_`. |
| `extraArgs` | list of text | no | Arguments passed to the `.exe`. |

Name the game's own `.exe` where you can. One that starts the real game and exits works too, as long
as it does so within three minutes of the launch; an `.exe` that exits later ends the session.

### Paths

Every path points at a file **inside your package**, written relative to the package
folder. A package can never reach files elsewhere on the cabinet:

| You write | Resolved to |
|---|---|
| `mygame.iso` (file at the package root) - `isoPath`, `exe` | `<package>/mygame.iso` |
| `bin/mygame.exe`, `build/MyGame.x86_64` (file in a subfolder) | `<package>/bin/mygame.exe` |
| `run.sh` (bare name) - `executable` only | `<package>/run.sh` **if that file exists in the package**, otherwise looked up on the system `PATH` (e.g. `retroarch`) |
| `/opt/games/thing`, `~/Games/thing`, `../other-game/disc.iso` | **error** - the package is skipped |

Absolute paths, `~` and `..` segments are rejected anywhere in `path`, `isoPath`, `exe`,
`workingDir` and `memoryCards`, and so is a symbolic link inside the package that leads
outside it - for `manifest.yaml` and `help.md` too.
A leading `./` is fine (`./run.sh`). `workingDir` follows the same rules. `prefix` is
not a package path - leave it out.

For packaged executables the default working directory is the executable's own folder,
so games that load data relative to "the current directory" work out of the box.

---

## Saved progression (`saves`)

Tells the launcher which files are a player's progress. It works for **every kind of game** -
Steam, native, Proton, PlayStation. A player who is signed in on the cabinet then gets their own
save: it is put in place right before the game starts, collected when it ends, and kept on their
SideQuest profile, so they continue on any cabinet. Games with it show "Saved progression".

```yaml
saves:
  folder: ~/.local/share/NeonDerby      # where the game saves
  files:                                # what belongs to the save
    - "Saves/"                          # this folder and everything in it
    - "profile-*.dat"                   # wildcards
    - "!*.log"                          # but not these
```

**`folder`** - one folder; every rule counts from here:

| You write | Meaning |
|---|---|
| `~/.config/MyGame` | Below the home folder of the cabinet's user. |
| `/mnt/data/MyGame` | An absolute path. |
| `data/saves` (or `.`) | Inside your package, for games that save next to the program. |
| `{memoryCards}` | The emulator's own memory-card folder (`pcsx2` / `duckstation` options). |
| `{prefix}/drive_c/users/steamuser/AppData/LocalLow/Studio/Game` | The Windows environment of a `proton` option, or of a Steam game that runs through Proton. |

**`files`** - a list of rules written like a `.gitignore`, but the other way round: a rule
*includes* files, `!` takes them out again. The **last** rule that fits a file decides.

| Rule | Includes |
|---|---|
| `*.sav` | Every `.sav` file, at any depth (a name without `/`). |
| `/*.sav` | Only those directly in the folder. |
| `Saves/` | Every folder `Saves` with everything in it. |
| `data/slot?.bin` | `data/slot1.bin`, … - a rule with a `/` inside counts from the folder. `?` is one character, `[1-3]` one of several. |
| `data/**/*.bin` | `.bin` files at any depth below `data/`. |
| `!settings.ini` | Leaves `settings.ini` out again. |
| `# note` | A comment. |

Names are case-sensitive, always with `/` between folders. A list with a single rule can be
written as text (`files: "*.sav"`).

**One memory card per game** (PCSX2, DuckStation): point at that card.

```yaml
saves:
  folder: "{memoryCards}"
  files: ["Burnout 3 - Takedown.ps2"]   # a folder-format card works too
```

Good to know:

- Include only progress. Leave out graphics settings, key bindings, caches and logs: they belong
  to the cabinet, not to the player.
- A player's first session starts **without** a save, like a fresh install. Guests (nobody signed
  in) keep playing on the cabinet's own files, which are set aside while a player plays and are
  never uploaded.
- The player's files are symbolic links in the save folder, leading to the cabinet's copy of their
  save (`<appdata>/remote/players/`). Every launch checks for a newer version and downloads what
  is missing; a copy nobody used for a month is deleted. A game or emulator in a sandbox must be
  allowed to reach that folder, e.g. for the PCSX2 Flatpak
  `flatpak override --user --filesystem=~/.local/share/bar.side-quest.launcher net.pcsx2.PCSX2`.
- Changes are uploaded when the game has ended. If the cabinet can't find out which save a player
  has (no connection), or can't load it within a minute, it doesn't start the game for them rather
  than risk their progress; after signing out they can play as a guest.
- A new version replaces the whole package folder. What guests saved in there is kept, as far as
  its rules or those of the version before name it; a file that came with the package and never
  changed is replaced by the new version's. Without `saves`, everything a game wrote into its
  package folder is gone.
- At most 256 files and 256 MB per save, 64 MB per file.
- **Steam Cloud** must be switched off for the game on the cabinet, or Steam overwrites one
  player's files with another's.
- A launch option with preset memory cards (`memoryCards`) keeps those. `saves` can't be combined with a
  `personal-save` option - it replaces it.
- Symbolic links of your own are not followed, and the launcher's own data, SSH / GPG keys and autostart
  folders are out of reach whatever the rules say. Links, and files with a backslash or a control
  character in their name, are never part of a save; the launcher's log names them.
- A mistake in `saves` doesn't stop the game: it is logged, and nobody's progress is kept.
  `side-launcher-cli check` reports it.

### New game, shared game, presets

By default a signed-in player continues their own save and a guest plays on the cabinet's files.
To let players choose, give the game several launch options that start the same thing, each with
its own `save` or `preset`:

```yaml
launchers:
  - type: steam
    appId: 504230
    save: own
  - type: steam
    appId: 504230
    save: new
  - type: steam
    appId: 504230
    save: shared
  - type: steam
    appId: 504230
    label: Everything unlocked
    description: A 100 % save - try any level.
    preset: saves/complete          # saves/complete/Saves/slot1.sav, …
  - type: steam
    appId: 504230
    label: Chapter 3, together
    description: Everybody continues the same game.
    preset: saves/chapter-3
    keepProgress: true
```

| Option | Starts from | What happens to the progress |
|---|---|---|
| `save: own` | The signed-in player's save. A guest is asked to sign in; hidden on cabinets without player sign-in (unless it is all there is). | Kept on their profile. |
| `save: new` | Nothing, like a fresh install. | Becomes the signed-in player's save, once the game has saved something; their earlier save stays in the history on their profile. A guest's is thrown away. |
| `save: shared` | The cabinet's own files, whoever plays. | Stays on the cabinet for the next player. |
| `preset: <folder>` | The save in that folder, fresh every time. Also works on cabinets without player sign-in. | Thrown away. |
| `preset: <folder>` with `keepProgress: true` | The game's common save of that preset: where the last player stopped, on any cabinet. The save in the folder the first time, and again after a reset on the SideQuest platform. The same for guests and signed-in players. | Kept for the next player, on every cabinet (never anybody's own save). On a cabinet without remote management it stays on that cabinet. |
| neither | The player's save when signed in, otherwise the cabinet's files. | As `own` or `shared`. |

- The preset folder stands for the save **folder**: put the files in it under the same paths
  (`Saves/slot1.sav` for the rule `Saves/`). Files the rules don't include are ignored, and a
  preset without any fitting file doesn't start.
- A **common save** (`keepProgress: true`) is one per game and preset folder. When the game ends,
  the files that changed are uploaded and the next launch on any cabinet continues from them; a
  signed-in player's own save is never touched by it. A cabinet that can't reach the platform
  starts on its own copy (or the preset) and uploads later: the newest upload wins, and the
  platform keeps the versions it replaces so the game's maintainers can restore one. The limits
  of a player's save apply. Previews of a draft play it like a plain preset and keep nothing.
- `keepProgress` without `preset` is ignored (with a warning).
- `own`, `new` and `shared` need no `label` or `description`: the launcher has its own, in the
  player's language.
- Without `saves`, `save`, `preset` and `keepProgress` are ignored. For a PlayStation game without `saves` there
  are [preset memory cards](#memory-cards).

---

## Images

All images are optional, discovered by name, and may be `.jpg`, `.jpeg`, `.png` or
`.webp` (`.jpg` is preferred; if two files differ only by extension, `.jpg` wins). Use
sRGB, no transparency except for the logo. Keep files reasonably small - a few hundred
KB each is plenty for a 1080p screen.

| File | Shape | Recommended size | How it's shown |
|---|---|---|---|
| `cover.jpg` | **square (1:1)** | 600 × 600 or larger | Carousel tile, a square with rounded corners: about 12.5 rem while selected, 9.5 rem otherwise. It is also shown on the launch countdown. The launcher makes its own tile-sized copy for the carousel, so a larger cover costs nothing while scrolling. Non-square images are cropped to fill (centred), so keep the important part in the middle and avoid small text near the edges. |
| `background.jpg` | 16:9 | 1920 × 1080 | Full-screen while your game is selected. The left third (title and description) and the bottom third (carousel) are darkened so text stays readable; the upper right is shown almost untouched, so that is where the subject of the picture should be. Choose a calm image; it doesn't need your title. |
| `logo.png` | wide, transparent | ~600 × 200 (PNG with alpha) | Replaces the text title above the game's description and in the in-game overlay. Light artwork works best on the dark UI. Omit it and the title is shown as text. |
| `screenshots/<n>.jpg` | 16:9 | 1920 × 1080 | Screenshot viewer and attract-mode slideshow (shown full-screen with a slow pan/zoom). 3-8 images. |
| `launch/<n>.jpg` | **square (1:1)**, same as the cover | 600 × 600 | Tile for the *n*-th launch option in the launch-options row. |

Numbered folders (`screenshots/`, `launch/`):

- Files must be named `<number>.<ext>`: `1.jpg`, `2.jpg`, … - leading zeros are fine
  (`01.jpg`).
- They are ordered **numerically** (`2.jpg` before `10.jpg`). Gaps are allowed.
- Files with any other name (`title.jpg`, `notes.txt`) are ignored.
- In `launch/`, the number is the position of the option in `launchers`, starting at 1.
  An image whose number has no matching option is ignored (with a warning); an option
  without an image shows the game's cover instead (or a numbered tile if there is no
  cover either).

---

## `help.md`

An optional Markdown file with whatever a player needs to know: rules, goals, tips,
special controls. It is the first thing in the in-game menu (**Guide** button, tab **Controls &
help**), below the [controller layout](#controller-layout-controllerlayout). A game started in PCSX2
or DuckStation, or a challenge (`executable`) of a game that otherwise runs in one, also shows where
the PlayStation buttons are on the cabinet's Xbox controllers.

- Standard Markdown: headings, paragraphs, lists, bold/italic, tables, code.
- Write it in the cabinet's language (ask us which one; usually English).
- Rendering is sandboxed: raw HTML scripts and event handlers are stripped, and links
  are not clickable on the cabinet - write URLs out if they matter, or use `qrUrl`.
- Images (`.svg`, `.jpg`/`.jpeg`, `.png`, `.gif`, `.webp`) can be shown from **inside the
  package**, written relative to the package folder - see [Images in help.md](#images-in-helpmd).
- Keep it short - it is read on a TV with a gamepad. Long pages scroll.
- Don't duplicate the controller layout here if you provide `controllerLayout`.

If a game has neither `help.md` nor `controllerLayout` and isn't a PlayStation game, the launcher's
general help page is shown instead.

### Images in help.md

Put the images anywhere in the package (a `help/` folder keeps things tidy) and
reference them relative to the package folder:

```markdown
![Track map](map.gif)

![Boost pads](help/boost-pads.png)
```

- Allowed types: `.svg`, `.jpg` / `.jpeg`, `.png`, `.gif`, `.webp` (animated GIFs and WebPs play).
- Names are case-sensitive: `help/Map.PNG` and `help/map.png` are different files.
- Only files from your own package are shown. Web URLs (`https://…`), absolute paths
  (`/…`), `..` segments and other file types are dropped - the image simply doesn't
  appear. `side-launcher-cli check` warns about each one, and about images that are
  missing from the package.
- File names with spaces need angle brackets: `![Map](<help/track map.png>)`.
- Images are scaled down to the width of the help panel, never up. ~1000 px wide is
  plenty.

---

## Controller layout (`controllerLayout`)

Tell players what each button does. The launcher draws a controller with each listed
button and its label on the game's help page. Labels are short phrases - 1-3 words.

```yaml
controllerLayout:
  leftStick: Move
  a: Jump
  b: Dash
  x: Grab
  rt: Sprint
  menu: Pause
```

Keys refer to the button positions of an Xbox-style controller (the cabinet's
controllers):

| Key | Button |
|---|---|
| `a`, `b`, `x`, `y` | Face buttons (A bottom, B right, X left, Y top) |
| `lb`, `rb` | Left / right bumper |
| `lt`, `rt` | Left / right trigger |
| `leftStick`, `rightStick` | Moving the left / right stick |
| `leftStickPress`, `rightStickPress` | Clicking the stick in (aliases: `l3`, `r3`) |
| `dpad` | The whole D-pad |
| `dpadUp`, `dpadDown`, `dpadLeft`, `dpadRight` | Single D-pad directions |
| `view` | The small left-centre button (View / Back / Select; aliases: `back`, `select`) |
| `menu` | The small right-centre button (Menu / Start; alias: `start`) |

- Keys are case-insensitive (`LeftStick` works).
- Unknown keys are ignored with a warning; empty labels are dropped.
- The **Guide** (Xbox logo) button is reserved by the launcher for its own menu - don't
  map it.

---

## Errors vs. warnings

The launcher is forgiving: a problem in one package never stops the cabinet.

**Errors** - the package is skipped and the game does not appear:

- The folder name is not a valid [game id](#the-game-id).
- `manifest.yaml` is missing, unreadable, larger than 1 MiB, or not valid YAML.
- A required field (`title`, `developer`, `players`, `releaseDate`, `launchers`) is
  missing, or a field has the wrong type (e.g. a list where text is expected).
- `launchers` is empty, an entry has an unknown `type`, or misses a field its type
  requires (`path`, `appId`, `isoPath`, `exe`).
- A `path`, `isoPath`, `exe` or `workingDir` that points outside the package: absolute,
  starting with `~`, containing `..`, or a symbolic link leading out (see [Paths](#paths)).

**Warnings** - the game is shown, but something is off:

- No `cover.jpg`.
- Unknown keys in `manifest.yaml` or in `controllerLayout`.
- `saves` that can't be used (the game runs, but progress isn't kept).
- A `launch/<n>.jpg` that doesn't match any launch option.
- An unreadable `help.md`, or one larger than 1 MiB.

The [validator](#for-operators-validating-and-installing) additionally warns about
missing labels/descriptions/pictures when there are several launch options, country
values that aren't ISO codes, launch paths that point to files missing from the
package, and [help.md images](#images-in-helpmd) that won't be shown.

---

## Complete example

A game shipped with its own Linux build, offering two modes:

```text
neon-derby/
├── manifest.yaml
├── cover.jpg
├── background.jpg
├── logo.png
├── help.md
├── screenshots/
│   ├── 1.jpg
│   ├── 2.jpg
│   └── 3.jpg
├── launch/
│   ├── 1.jpg
│   └── 2.jpg
└── build/
    ├── NeonDerby.x86_64
    └── NeonDerby_Data/…
```

`manifest.yaml`:

```yaml
# Neon Derby - game package for SideLauncher (docs: game-packages.md)
title: Neon Derby
developer: Glowstick Games
publisher: Glowstick Games          # optional - omit when it's the developer
players: "1-4"                      # free text
country: [HU, AT]                   # ISO codes; one code also works: HU
releaseDate: 2025
tags: [Racing, Party, Local Multiplayer]

qrUrl: "https://store.steampowered.com/app/0000000/"
qrLabel: "Wishlist on Steam"

description: |
  Neon Derby is a couch racing game for up to four players, where every lap
  rewires the track.

  Bump your friends into the void, grab boosts, and survive the final lap.

launchers:
  - label: Grand Prix                # tile picture: launch/1.jpg
    description: Race a 4-track cup against friends or bots.
    type: executable
    path: build/NeonDerby.x86_64     # relative → inside this package
    args: ["--mode=gp", "--fullscreen"]

  - label: Battle Arena              # tile picture: launch/2.jpg
    description: Last car standing wins. 2-4 players.
    type: executable
    path: build/NeonDerby.x86_64
    args: ["--mode=arena", "--fullscreen"]

controllerLayout:
  leftStick: Steer
  rt: Accelerate
  lt: Brake
  a: Boost
  b: Drift
  menu: Pause
```

`help.md`:

```markdown
## How to play

- Finish 3 laps before everyone else.
- Boost pads refill your boost meter - **A** fires it.
- Falling off the track costs you 3 seconds.

## Battle Arena

The last car on the platform wins the round. First to 5 rounds wins.
```

A Steam game needs nothing but metadata and artwork:

```yaml
title: Drunken FC
developer: Red Herring Labs
players: "1-4"
country: HU
releaseDate: 2024
tags: [Sports, Party, Co-op]
description: |
  Football, but everyone has had far too much to drink.
launchers:
  - type: steam
    appId: 2396590
```

---

## The `side-launcher-cli` tool

`side-launcher-cli` is a single executable for Linux and Windows (download it from the
[releases page](https://github.com/SideQuestBar/launcher/releases); full reference in
[cli/README.md](../cli/README.md)). It needs nothing else installed.

```bash
side-launcher-cli new                 # answer a few questions → my-game/manifest.yaml + screenshots/
side-launcher-cli steam 504230        # or start from a Steam store page (id or URL)
side-launcher-cli itch https://studio.itch.io/game   # or from an itch.io game page
side-launcher-cli check my-game/      # the launcher's own validation, as errors and warnings
side-launcher-cli pack my-game/       # validate, then write my-game.zip ready to send
```

`check` prints an inventory (cover, background, logo, screenshots, one line per launch
option with its picture, help page, mapped controls), then the **errors** that would make
the launcher skip the package and the **warnings** it would tolerate - the same split as
[Errors vs. warnings](#errors-vs-warnings). `pack` refuses to zip a package with errors,
leaves out archiver junk and keeps executable bits, so a zip from `pack` always follows
the [zip rules](#sending-a-package-zip-rules).

---

## Pre-submission checklist

- [ ] The folder is named after the game id (lower-case, hyphens, no spaces).
- [ ] `manifest.yaml` is at the package root and contains `title`, `developer`,
      `players`, `releaseDate` and at least one entry under `launchers`.
- [ ] Every launch option starts the game **full-screen** and the game can be quit
      from a gamepad (or exits on its own) - the cabinet has no keyboard.
- [ ] With several launch options: each has a `label`, a `description` and a
      `launch/<n>.jpg` picture.
- [ ] Paths to shipped files are relative to the package (`build/Game.x86_64`), and
      executables keep their executable bit.
- [ ] `cover.jpg` is square, `background.jpg` and screenshots are 16:9.
- [ ] Screenshots are numbered `screenshots/1.jpg`, `2.jpg`, …
- [ ] `country` uses two-letter ISO codes.
- [ ] Optional: `logo.png` (transparent), `help.md`, `controllerLayout`, `qrUrl`.
- [ ] `side-launcher-cli check <your.zip>` reports `OK` (or you sent the zip and asked us to run
      it).

---

## For operators: validating and installing

Use the same `side-launcher-cli` binary (or `bun run cli …` from the launcher repository).

```bash
# Check one or more packages (zip, package folder, or a whole games/ folder).
side-launcher-cli check neon-derby.zip
side-launcher-cli check ~/.local/share/bar.side-quest.launcher/games

# Validate and install. Refuses to replace an existing package without --force.
side-launcher-cli install neon-derby.zip
side-launcher-cli install neon-derby.zip --id neon-derby --games-dir /path/to/games --force

# Install and list the game under a category in config.yaml in one go.
side-launcher-cli install neon-derby.zip --category Racing
```

`check` prints an inventory (cover, background, logo, number of screenshots, one line
per launch option with its picture, help page, mapped controls) followed by errors and
warnings, and exits non-zero when any package is invalid.

`install` installs into `./games` if a `config.yaml` exists in the current directory
(development checkout), otherwise into the launcher's data directory
(`$XDG_DATA_HOME/bar.side-quest.launcher/games`, usually
`~/.local/share/bar.side-quest.launcher/games`). Archives are extracted into a
temporary folder first; nothing inside them is executed, and Unix permission bits are
restored so packaged executables stay executable.

An installed game appears in the carousel once its id is listed in a category in
`config.yaml` (`--category` does that for you) and the launcher has restarted. A
running launcher picks up new and changed packages by itself, but reads
`config.yaml` only at startup. Without any category configured, every installed
game is listed under **All games** and shows up without a restart:

```yaml
categories:
  - label: Racing
    games: [neon-derby, drunken-fc]
```

To scaffold a package for a Steam game from its store page, run
`side-launcher-cli steam <app id or store URL>`. For a game published on itch.io,
`side-launcher-cli itch <page URL>` pulls the title, authors, genre, tags, player count,
description, cover and screenshots from the page; download the build from the page into
the package afterwards and point the launch option at it.
