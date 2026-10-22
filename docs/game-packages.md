# Game packages

This document describes how to package a game for **SideLauncher**, the full-screen,
controller-driven launcher that runs our arcade cabinets. If you are a game developer
and we asked you to "send us a package", this is everything you need: one folder (or
one `.zip`) containing your game's metadata, artwork and, optionally, the game itself.

Nothing else is needed on your side - no code, no SDK. The launcher reads the folder,
shows your game in its carousel and starts it when a player presses **A**.

- [At a glance](#at-a-glance)
- [Folder layout](#folder-layout)
- [Sending a package (zip rules)](#sending-a-package-zip-rules)
- [The game id](#the-game-id)
- [`manifest.yaml` reference](#manifestyaml-reference)
- [Launch options (`launchers`)](#launch-options-launchers)
- [Images](#images)
- [`help.md`](#helpmd)
- [Controller layout (`controllerLayout`)](#controller-layout-controllerlayout)
- [Errors vs. warnings](#errors-vs-warnings)
- [Complete example](#complete-example)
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
| `help.md` | optional | Game-specific help page (rules, tips, controls). |
| anything else | optional | Your game files. Point launch options at them with relative paths. |

File and folder names are matched **case-insensitively** (`Cover.JPG` works), but please
stick to the lower-case names above.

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

The manifest is a [YAML](https://yaml.org) file encoded as UTF-8. Keys are
case-sensitive and use `camelCase`. Minimal valid manifest:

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
| `qrUrl` | text (URL) | no | Rendered as a QR code next to the description (store page, website, wishlist link). |
| `qrLabel` | text | no | Caption above the QR code, e.g. `"Wishlist on Steam"`. |
| `launchers` | list | **yes** | One or more launch options, at least one. See [Launch options](#launch-options-launchers). `launcher` is accepted as an alias - use one or the other, not both. |
| `controllerLayout` | mapping | no | What each controller button does in your game. See [Controller layout](#controller-layout-controllerlayout). |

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
- **Several entries**: pressing **A** (or **down**) opens a scrollable row of tiles, one per
  option, showing its picture (`launch/<n>.jpg`), `label` and `description`. The player
  picks with **left / right** and starts with **A**; **B** (or **up**) closes the row.

Every entry has these common fields plus the fields of its `type`:

| Field | Type | Required | Notes |
|---|---|---|---|
| `type` | text | **yes** | One of `executable`, `steam`, `pcsx2`, `duckstation`, `proton`. |
| `label` | text | when there are several options | Short name on the tile, e.g. `Story mode`. Falls back to "Option 1", "Option 2", … |
| `description` | text | when there are several options | One or two sentences explaining the option. |

The *n*-th entry (counting from 1) uses `launch/<n>.jpg` as its picture.

### `type: executable` - a native Linux binary or script

| Field | Type | Required | Notes |
|---|---|---|---|
| `path` | text | **yes** | The program to run. See [Paths](#paths). |
| `args` | list of text | no | Command-line arguments, e.g. `["--fullscreen"]`. |
| `workingDir` | text | no | Working directory. Defaults to the folder containing `path` when the program is shipped inside the package; otherwise the launcher's own working directory. |

The process is started directly (no shell), so shell syntax in `args` (`$VAR`, `~`,
pipes) is not interpreted. Use a small wrapper script if you need it.

### `type: steam` - a game installed through Steam

| Field | Type | Required | Notes |
|---|---|---|---|
| `appId` | whole number | **yes** | The Steam app id, from the store URL: `store.steampowered.com/app/`**`504230`**`/…` |

Steam must be installed and logged in on the cabinet; the game must be installed.

### `type: pcsx2` - PlayStation 2 disc image

| Field | Type | Required | Notes |
|---|---|---|---|
| `isoPath` | text | **yes** | Disc image (`.iso`, `.chd`, …). See [Paths](#paths). |
| `extraArgs` | list of text | no | Replaces the cabinet's default PCSX2 arguments (normally `-bigpicture -fullscreen`). Omit to use the defaults. |

### `type: duckstation` - PlayStation 1 disc image

| Field | Type | Required | Notes |
|---|---|---|---|
| `isoPath` | text | **yes** | Disc image (`.bin`/`.cue`, `.chd`, …). See [Paths](#paths). |
| `extraArgs` | list of text | no | Replaces the cabinet's default DuckStation arguments (normally `-batch -fullscreen`). |

### `type: proton` - a Windows `.exe` through Proton

| Field | Type | Required | Notes |
|---|---|---|---|
| `exe` | text | **yes** | The Windows executable. See [Paths](#paths). The game runs with the `.exe`'s folder as working directory. |
| `prefix` | text | no | Wine prefix directory. Defaults to a per-game prefix managed by the cabinet - leave it out. |
| `extraEnv` | mapping | no | Extra environment variables, e.g. `{ DXVK_HUD: "fps" }`. Only graphics / compatibility variables are honoured: names starting with `DXVK_`, `VKD3D_`, `VK_`, `PROTON_`, `PROTONFIXES_`, `WINE`, `STEAM_`, `MANGOHUD`, `SDL_`, `RADV_`, `MESA_`, `__GL`, `__NV_`, `GAMEMODE` or `GAMESCOPE_`. |
| `extraArgs` | list of text | no | Arguments passed to the `.exe`. |

### Paths

Paths let you point at files **inside your package**, so a package can carry the
complete game:

| You write | Resolved to |
|---|---|
| `bin/MyGame.x86_64` (relative, contains `/`) | `<package>/bin/MyGame.x86_64` |
| `run.sh` (bare name) - `executable` only | `<package>/run.sh` **if that file exists in the package**, otherwise looked up on the system `PATH` (e.g. `retroarch`) |
| `disc.iso` (relative) - `isoPath`, `exe` | always `<package>/disc.iso` |
| `/opt/games/thing` (absolute) | used as-is |
| `~/Games/thing` | the cabinet user's home directory |

`workingDir`, when relative, is also resolved against the package folder. `prefix` is
not - leave it out.

For packaged executables the default working directory is the executable's own folder,
so games that load data relative to "the current directory" work out of the box.

---

## Images

All images are optional, discovered by name, and may be `.jpg`, `.jpeg`, `.png` or
`.webp` (`.jpg` is preferred; if two files differ only by extension, `.jpg` wins). Use
sRGB, no transparency except for the logo. Keep files reasonably small - a few hundred
KB each is plenty for a 1080p screen.

| File | Shape | Recommended size | How it's shown |
|---|---|---|---|
| `cover.jpg` | **square (1:1)** | 600 × 600 or larger | Carousel tile, a ~13 rem square with rounded corners. Non-square images are cropped to fill (centred), so keep the important part in the middle and avoid small text near the edges. |
| `background.jpg` | 16:9 | 1920 × 1080 | Full-screen behind the menus, darkened and partly covered by text panels. Choose a calm image; it doesn't need your title. |
| `logo.png` | wide, transparent | ~600 × 200 (PNG with alpha) | Replaces the text title in the info panel and in the in-game overlay. Light artwork works best on the dark UI. Omit it and the title is shown as text. |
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
special controls. It is shown from the in-game menu (**Guide** button → **Help**),
together with the [controller layout](#controller-layout-controllerlayout).

- Standard Markdown: headings, paragraphs, lists, bold/italic, tables, code.
- Write it in the cabinet's language (ask us which one; usually English).
- Rendering is sandboxed: raw HTML scripts and event handlers are stripped, and links
  are not clickable on the cabinet - write URLs out if they matter, or use `qrUrl`.
- Images inside help.md are not supported.
- Keep it short - it is read on a TV with a gamepad. Long pages scroll.
- Don't duplicate the controller layout here if you provide `controllerLayout`.

If a game has neither `help.md` nor `controllerLayout`, the launcher's general help page
is shown instead.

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
- `manifest.yaml` is missing, unreadable, or not valid YAML.
- A required field (`title`, `developer`, `players`, `releaseDate`, `launchers`) is
  missing, or a field has the wrong type (e.g. a list where text is expected).
- `launchers` is empty, an entry has an unknown `type`, or misses a field its type
  requires (`path`, `appId`, `isoPath`, `exe`).

**Warnings** - the game is shown, but something is off:

- No `cover.jpg`.
- Unknown keys in `manifest.yaml` or in `controllerLayout`.
- A `launch/<n>.jpg` that doesn't match any launch option.
- An unreadable `help.md`.

The [validator](#for-operators-validating-and-installing) additionally warns about
missing labels/descriptions/pictures when there are several launch options, country
values that aren't ISO codes, and launch paths that point to files missing from the
package.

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

## Pre-submission checklist

- [ ] The folder is named after the game id (lower-case, hyphens, no spaces).
- [ ] `manifest.yaml` is at the package root and contains `title`, `developer`,
      `players`, `releaseDate` and at least one entry under `launchers`.
- [ ] Every launch option starts the game **full-screen** and the game can be quit
      from a gamepad (or exits on its own) - the cabinet has no keyboard.
- [ ] With several launch options: each has a `label`, a `description` and a
      `launch/<n>.jpg` picture.
- [ ] Paths to shipped files are relative (`build/Game.x86_64`), and executables
      keep their executable bit.
- [ ] `cover.jpg` is square, `background.jpg` and screenshots are 16:9.
- [ ] Screenshots are numbered `screenshots/1.jpg`, `2.jpg`, …
- [ ] `country` uses two-letter ISO codes.
- [ ] Optional: `logo.png` (transparent), `help.md`, `controllerLayout`, `qrUrl`.
- [ ] Ran `bun run games:check <your.zip>` if you have the launcher repository, or
      sent the zip and asked us to.

---

## For operators: validating and installing

Run these from the launcher repository (requires [Bun](https://bun.sh) and `unzip`).

```bash
# Check one or more packages (zip, package folder, or a whole games/ folder).
bun run games:check neon-derby.zip
bun run games:check ~/.local/share/bar.side-quest.launcher/games

# Validate and install. Refuses to replace an existing package without --force.
bun run games:import neon-derby.zip
bun run games:import neon-derby.zip --id neon-derby --games-dir /path/to/games --force
```

`games:check` prints an inventory (cover, background, logo, number of screenshots, one
line per launch option with its picture, help page, mapped controls) followed by errors
and warnings, and exits non-zero when any package is invalid.

`games:import` installs into `./games` if a `config.yaml` exists in the current
directory (development checkout), otherwise into the launcher's data directory
(`$XDG_DATA_HOME/bar.side-quest.launcher/games`, usually
`~/.local/share/bar.side-quest.launcher/games`). Archives are extracted into a
temporary folder first; nothing inside them is executed.

An installed game appears in the carousel once its id is listed in a category in
`config.yaml`, then restart the launcher:

```yaml
categories:
  - label: Racing
    games: [neon-derby, drunken-fc]
```

To scaffold a package for a Steam game from its store page, run
`bun run games:add-steam`. To convert an old config that listed games inline under
`games:`, run `bun run migrate:config <path/to/config.yaml>` (see
[configuration.md](configuration.md#migrating-from-inline-games)).
