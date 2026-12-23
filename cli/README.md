# side-launcher-cli

Command-line tool for **SideLauncher game packages**: the folder (or zip) a
game studio hands over so their game shows up on the cabinet. It creates
packages, validates them with the same rules the launcher applies at boot,
zips them for delivery and installs them into a launcher.

Runs on Linux and Windows (and macOS) as a single executable - no Bun, Node
or `unzip` needed. The package format itself is specified in
[`docs/game-packages.md`](../../docs/game-packages.md).

## Install

Download the binary for your platform from the launcher's
[GitHub releases](https://github.com/SideQuestBar/launcher/releases)
(`side-launcher-cli-<version>-linux-x64`, `side-launcher-cli-<version>-windows-x64.exe`, …),
rename it to `side-launcher-cli` / `side-launcher-cli.exe` and put it on your `PATH`. On Linux
and macOS make it executable first (`chmod +x side-launcher-cli`).

Working from the launcher repository instead? `bun run cli <command>`
runs it from source, and `bun run cli:build` compiles the binaries into
`cli/dist/`.

## Commands

```bash
side-launcher-cli new                       # interactive: write a manifest.yaml skeleton
side-launcher-cli steam 504230              # scaffold from a Steam store page (id or URL)
side-launcher-cli itch https://studio.itch.io/game   # scaffold from an itch.io game page
side-launcher-cli check my-game/            # validate a folder, a zip or a whole games/ folder
side-launcher-cli pack my-game/             # validate, then zip as my-game.zip
side-launcher-cli install my-game.zip       # validate and install into a launcher's games/
side-launcher-cli <command> --help          # every option of a command
```

### `new`

Asks for title, credits, player count, country, release year, tags, the
launch option (`executable`, `steam`, `pcsx2`, `duckstation` or `proton`)
and a description, then writes `<out>/<id>/manifest.yaml` and a
`screenshots/` folder. Add `cover.jpg`, `background.jpg`, screenshots and
your game files, run `check`, then `pack`.

`--out <dir>` picks the parent folder (default: `./games` when a
`config.yaml` sits in the current directory, otherwise the current
directory). `--yes` accepts every default, and fails when one can't be used
(an id that is taken).

### `steam`

Fetches the title, developers, publishers, release year, genres and
description from Steam's public store API, downloads the library cover
(2:3 capsule, falling back to the wide header), the hero background, the
transparent logo and up to six screenshots, and writes a manifest with a
`steam` launch option. Images keep the format Steam serves (JPEG or PNG)
under the launcher's conventional names; the launcher accepts both. Pictures
the folder already has are kept.

A scaffold only produces the package folder and never touches a launcher's
`config.yaml`; filing the game under a category is the operator's step
(`install --category`).

### `itch`

Takes an itch.io game page (`https://<studio>.itch.io/<game>`) and reads
what the page shows publicly - no itch.io account or API key: the title,
authors, genre and tags, release year, player count, the description and
the full-size screenshots. The cover and the screenshots are downloaded;
itch has no hero or logo art, so the first screenshot doubles as the
background. Animated GIFs (common for itch covers) are skipped with a note,
as the launcher only shows JPEG, PNG and WebP.

itch.io does not let tools fetch game builds, so the launch option is asked
for as in `new` (default: an `executable` under `bin/`). The downloads
listed on the page are printed as a reminder of what to fetch into the
package. Pages without a Windows, Linux or macOS build (browser or mobile
games) are flagged. `--out` and `--yes` work as for `steam`.

### `check`

Prints an inventory per package (cover, background, logo, screenshot
count, one line per launch option with its tile, help page, mapped
controls), then **errors** (the launcher would skip the package) and
**warnings** (the launcher tolerates them). Exits `1` when any package has
errors. A folder without its own `manifest.yaml` is treated as a games
library and every package inside it is checked.

Zips are extracted to a temporary folder first. Archives with absolute
paths, `..` components, symlinks that lead outside the package or files
stored inside a symlink are refused; nothing inside is ever executed. On
Linux, executables referenced by an `executable` launch option are checked
for their executable bit.

### `pack`

Validates the folder, then writes `<id>.zip` with everything under a
single top-level `<id>/` folder - the layout the launcher operators expect.
Archiver junk (`.DS_Store`, `Thumbs.db`, `__MACOSX`) and `.git` are left
out; Unix permission bits and symlinks are kept, so pack on Linux or macOS
when your game needs an executable bit. A symlink that leads out of the
package is refused, as `check` and `install` refuse a zip with one: put the
file itself in its place. `--out <file>` renames the zip, `--store` skips
compression for already-compressed data.

### `install`

For operators. Validates a zip or folder and copies it to
`<games-dir>/<id>/`, refusing to replace an existing package without
`--force`. The games dir defaults to `./games` next to a `./config.yaml`
(a development checkout), otherwise the launcher's app data folder
(`~/.local/share/bar.side-quest.launcher/games` on Linux). `--category
<name>` also lists the game under that category in `config.yaml` (an
existing id or label, or a new label); restart the launcher afterwards.
Comments and layout of the file stay as they are. If it is laid out in a way
the command can't edit safely, it leaves the file alone, prints what to add
and exits `1`; the game is installed all the same.

## Exit codes

| Code | Meaning                                     |
| ---- | ------------------------------------------- |
| `0`  | success, every package valid                |
| `1`  | a package is invalid, or the command failed |
| `2`  | usage error                                 |

## Development

```bash
cd cli
bun test                 # unit + command tests (bun:test)
bun run typecheck
bun run build            # dist/side-launcher-cli-<version>-{linux-x64,linux-arm64,windows-x64}
```

The validator in `src/lib/package.ts` mirrors `src-tauri/src/games.rs`.
When the package format changes, update both plus `docs/game-packages.md`.
