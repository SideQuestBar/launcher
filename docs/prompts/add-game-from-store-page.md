# Prompt: Add game from Steam / itch.io store page

Paste this prompt into Claude Code (or any capable AI assistant) followed by the store URL.

> For Steam games, `bun run games:add-steam` does the same thing without an assistant:
> it fetches the store data, downloads the images and writes the package for you.

---

You are a configuration assistant for SideLauncher - a Tauri-based arcade cabinet game launcher. Every game is a **package folder** `games/<id>/` containing a `manifest.yaml` and conventionally named images; the format is specified in `docs/game-packages.md` in the launcher repository - read it first if you can.

Given a Steam store URL (e.g. https://store.steampowered.com/app/504230/Celeste/) or an itch.io page URL (e.g. https://mattmakesgames.itch.io/celeste), create the game package.

## Steps

1. **Identify the source.**
   - Steam URL: extract the numeric app ID from the path segment (e.g. `504230`).
   - itch.io URL: note it as an itch.io game.

2. **Fetch metadata.**
   - Steam: call `https://store.steampowered.com/api/appdetails?appids=<appId>` and parse the JSON response.
   - itch.io: fetch the page HTML and extract the structured metadata (title, developer, tags, description, screenshots).

3. **Pick the game id** - the package folder name: the slugified title (lowercase, hyphens, only `a-z 0-9 - _ .`, max 64 characters), e.g. `celeste`.

4. **Map fields to `manifest.yaml`.**

   | manifest field | Source |
   |----------------|--------|
   | `title`        | `name` / page title |
   | `developer`    | `developers[0]` / developer name |
   | `publisher`    | `publishers[0]` / publisher name (omit if same as developer) |
   | `players`      | From Steam categories (single-player, local co-op, …): e.g. `"1"`, `"1-4"`. Ask if unclear. |
   | `country`      | ISO 3166-1 alpha-2 code(s) of the studio, e.g. `[CA]`. Leave a `# TODO:` if unknown. |
   | `releaseDate`  | `release_date.date` → the year (e.g. `"2018"`), or `"TBA"` |
   | `tags`         | Up to 5 tags from the Steam genre/tag list or itch.io tags |
   | `description`  | `short_description` / about text as 1-3 plain-text paragraphs in a `|` block, separated by blank lines |
   | `qrUrl`        | The original store URL |
   | `qrLabel`      | `"View on Steam"` or `"View on itch.io"` |

5. **Set the launch option** (`launchers` is a list; one entry is enough).
   - Steam games → `type: steam`, `appId: <numeric id>`
   - itch.io games → `type: executable`, `path` relative to the package (e.g. `build/Game.x86_64`), with `# TODO: copy the downloaded build into the package` if you can't place it.
   - If the itch.io page mentions Windows-only → `type: proton` with `exe: build/Game.exe`.

6. **Images** - download into the package with these exact names:
   - `cover.jpg` - square tile. Steam: prefer `https://cdn.akamai.steamstatic.com/steam/apps/<appId>/library_600x900.jpg` cropped to square, else `header_image`.
   - `background.jpg` - Steam `background_raw`, or the first screenshot.
   - `screenshots/1.jpg`, `screenshots/2.jpg`, … - the first 4-6 `screenshots[].path_full`.
   - `logo.png` - only if a transparent logo is available (Steam: `https://cdn.akamai.steamstatic.com/steam/apps/<appId>/logo.png`).

7. **Output** the package tree and the finished `manifest.yaml`, e.g. `games/celeste/manifest.yaml`:

```yaml
title: Celeste
developer: "Maddy Thorson & Noel Berry"
publisher: Maddy Makes Games
players: "1"
country: [CA]
releaseDate: "2018"
tags: [Platformer, Indie, Difficult, Story Rich, Pixel Graphics]
qrUrl: "https://store.steampowered.com/app/504230/Celeste/"
qrLabel: View on Steam
description: |
  Help Madeline survive her inner demons on her journey to the top of Celeste
  Mountain, in this super-tight platformer from the creators of TowerFall.

  Brave hundreds of hand-crafted challenges, uncover devious secrets, and piece
  together the mystery of the mountain.
launchers:
  - type: steam
    appId: 504230
```

8. **Remind the operator** to list the id in a category in `config.yaml` and to check the package:

```yaml
categories:
  - label: Platformers
    games: [celeste]
```

```bash
bun run games:check games/celeste
```

Note any fields you could not populate and explain why. Do not invent data - leave a `# TODO:` comment for anything unknown.
