# Configuration Reference

The launcher reads its configuration from:

```
~/.config/sidequest-launcher/config.yaml
```

Copy the bundled example to get started:

```bash
cp config.yaml.example ~/.config/sidequest-launcher/config.yaml
```

In **development** builds the launcher also checks `./config.yaml` in the working directory first, which makes it easy to iterate without touching your production config.

---

## Sections

- [mqtt](#mqtt)
- [ui](#ui)
  - [Top notch](#top-notch)
  - [Idle mode](#idle-mode)
  - [Per-game playtime](#per-game-playtime)
- [runners](#runners)
- [categories](#categories)
- [games](#games)

---

## `mqtt`

Optional. Remove the section entirely to disable MQTT.

```yaml
mqtt:
  host: "192.168.1.100"
  port: 1883            # optional, default 1883
  username: "user"      # optional
  password: "pass"      # optional
  machine_id: "cab-01"  # optional, defaults to hostname
```

| Field | Type | Default | Description |
|---|---|---|---|
| `host` | string | — | MQTT broker hostname or IP |
| `port` | integer | `1883` | MQTT broker port |
| `username` | string | — | Broker username (optional) |
| `password` | string | — | Broker password (optional) |
| `machine_id` | string | hostname | Identifier used in MQTT topics |

See [mqtt.md](mqtt.md) for the full topic and payload reference.

---

## `ui`

All fields are optional. The entire section can be omitted.

```yaml
ui:
  languages: [en, fr, de, es]  # restrict available languages (null = show all)
  allowVolumeControl: true      # show volume slider in Settings
  allowRestart: true            # show Restart option
  allowShutdown: true           # show Shutdown option
  enableProfiles: false         # show avatar / profile UI
  showClock: false              # show a clock in the bottom-right corner
  launchDelaySecs: 5            # countdown seconds before launch (0 to disable)
  enablePlaytimeTracking: false # display per-game playtime totals
  notch:                        # optional branding pill at the top of the screen
    image: game-asset://logo.png
    text: "My Arcade"
  idleMode:                     # screensaver-style idle video playlist
    enabled: false
    timeoutSecs: 120
    playlist: []
```

| Field | Type | Default | Description |
|---|---|---|---|
| `languages` | `string[] \| null` | `null` | Language codes to show in Settings. `null` shows all. |
| `allowVolumeControl` | boolean | `true` | Show the volume slider |
| `allowRestart` | boolean | `true` | Show the Restart system button |
| `allowShutdown` | boolean | `true` | Show the Shutdown system button |
| `enableProfiles` | boolean | `false` | Show profile/avatar placeholder in the top bar |
| `showClock` | boolean | `false` | Show a clock in the bottom-right corner of the footer |
| `launchDelaySecs` | integer | `5` | Seconds to count down before launching. Set to `0` to launch immediately. |
| `enablePlaytimeTracking` | boolean | `false` | Show the per-game total playtime in the info panel. Persistence is unconditional; this only toggles the UI. |
| `notch` | object | _absent_ | Branding pill at the top of the screen. See [Top notch](#top-notch) below. |
| `idleMode` | object | _disabled_ | Idle-mode video playlist config. See [Idle mode](#idle-mode) below. |

### Top notch

When `notch` is present and at least one of `image` or `text` is set, a small frosted-glass pill is rendered at the top-centre of the screen. It sits above the main UI but below full-screen overlays (game running, lock, etc.).

```yaml
ui:
  notch:
    image: game-asset://logo.png  # any URL; game-asset:// resolves to the app data dir
    text: "My Arcade"             # short label; omit if you only want an image
```

| Field | Type | Description |
|---|---|---|
| `image` | string | URL to an image or logo rendered inside the notch. Supports `game-asset://`, `https://`, and any URL accepted elsewhere in the config. |
| `text` | string | Short text label rendered next to the image. |

Both fields are optional — set one or both. Omit the entire `notch` key (or set it to `null`) to hide the notch entirely.

### Idle mode

When `idleMode.enabled` is `true` and no input has been received for `timeoutSecs`, the launcher fades in a full-screen video player that loops through the configured playlist. Any keyboard or controller input dismisses the overlay (the input itself is swallowed — the first press just wakes the launcher, like a screensaver).

The overlay is suppressed while a game is running, while a modal is open (close confirmation, in-game menu, launch countdown), while the launcher is locked, and on any non-`main` view.

```yaml
ui:
  idleMode:
    enabled: true
    timeoutSecs: 120                                # idle threshold (default 120)
    playlist:
      - https://www.youtube.com/watch?v=dQw4w9WgXcQ # YouTube auto-detected
      - https://youtu.be/dQw4w9WgXcQ                # short-form YouTube URL
      - https://youtube.com/shorts/abc123xyz        # YouTube Shorts
      - https://example.com/clip.mp4                # any HTTP(S) video file
      - game-asset://idle/clip.mp4                  # local file under ~/.config/sidequest-launcher/games/
```

| Field | Type | Default | Description |
|---|---|---|---|
| `enabled` | boolean | `false` | Master switch for the idle overlay. |
| `timeoutSecs` | integer | `120` | Seconds of inactivity before the overlay fades in. |
| `playlist` | `string[]` | `[]` | List of media URLs played in order, then looped. |

The launcher detects the URL type automatically:

| URL pattern | Player | Notes |
|---|---|---|
| `youtube.com/watch?v=ID`, `youtu.be/ID`, `youtube.com/embed/ID`, `youtube.com/shorts/ID` | YouTube IFrame API | Muted, controls hidden; advances on the YouTube `ENDED` state event. |
| Anything else (HTTPS, HTTP, `game-asset://`) | Video.JS v10 (`background` preset) | MIME type inferred from extension (`.mp4`, `.webm`, `.mov`, `.ogg`); unknown extensions fall back to `video/mp4`. Advances on the `ended` / `error` event. |

The player is muted by default to satisfy browser autoplay policies in kiosk environments.

### Per-game playtime

The launcher records elapsed seconds for every game launch and accumulates the total per game id. Totals are persisted to:

```
~/.config/sidequest-launcher/playtime.json
```

The file is a flat `{ game_id: total_seconds }` map written atomically (temp file + rename). Tracking is always on; the `enablePlaytimeTracking` flag only controls whether the total is shown in the info panel. This means users who later opt in to the display already see meaningful numbers.

A missing or malformed `playtime.json` is logged and replaced with an empty store on the next save — playtime data loss never blocks launcher startup.

---

## `runners`

Global configuration for emulators and compatibility layers. Individual game entries can override these with `extraArgs`.

### `runners.proton`

```yaml
runners:
  proton:
    steamRoot: ~/.steam/root
    version: "Proton - Experimental"
    prefixRoot: ~/.proton
```

| Field | Default | Description |
|---|---|---|
| `steamRoot` | `~/.steam/root` | Steam installation directory |
| `version` | `"Proton - Experimental"` | Proton version directory under `steamRoot/steamapps/common/` |
| `prefixRoot` | `~/.proton` | Parent directory for per-game Wine prefixes |

### `runners.pcsx2`

```yaml
runners:
  pcsx2:
    appImage: ~/.local/bin/PCSX2.AppImage
    defaultArgs:
      - "-bigpicture"
      - "-fullscreen"
```

| Field | Default | Description |
|---|---|---|
| `appImage` | `pcsx2-qt` | Path to the PCSX2 binary or AppImage |
| `defaultArgs` | `[]` | Args passed to PCSX2 for every game (unless overridden per game) |

### `runners.duckstation`

```yaml
runners:
  duckstation:
    appImage: ~/.local/bin/DuckStation.AppImage
    defaultArgs:
      - "-fullscreen"
```

| Field | Default | Description |
|---|---|---|
| `appImage` | `duckstation-qt` | Path to the DuckStation binary or AppImage |
| `defaultArgs` | `[]` | Args passed to DuckStation for every game (unless overridden per game) |

---

## `categories`

Defines the category tabs shown in the carousel.

```yaml
categories:
  - id: arcade
    label: Arcade
    sortOrder: 0
  - id: rpg
    label: RPG
    sortOrder: 1
```

| Field | Type | Description |
|---|---|---|
| `id` | string | Unique identifier; referenced by game entries as `categoryId` |
| `label` | string | Display name shown in the category tab bar |
| `sortOrder` | integer | Ascending sort order for tabs |

---

## `games`

Each entry in the `games` list defines one game shown in the carousel.

### Required fields

| Field | Type | Description |
|---|---|---|
| `id` | string | Unique identifier for this game |
| `title` | string | Display name |
| `categoryId` | string | Must match an `id` in the `categories` list |
| `launcher` | object | How to launch the game — see [game-launchers.md](game-launchers.md) |

### Optional metadata

| Field | Type | Description |
|---|---|---|
| `developer` | string | Developer studio name |
| `publisher` | string | Publisher name (optional — omit if same as developer or unknown) |
| `players` | string | Player count, e.g. `"1"` or `"1-4"` |
| `country` | string | [ISO 3166-1 alpha-2](https://en.wikipedia.org/wiki/ISO_3166-1_alpha-2) country code (e.g. `US`, `JP`). Shown as a flag emoji. |
| `releaseDate` | string | Year or any string (e.g. `"2018"`, `"TBA"`) |
| `tags` | `string[]` | List of strings shown as pill chips |
| `description` | `string[]` | Array of paragraph strings shown in the info panel |

### Optional display assets

| Field | Type | Description |
|---|---|---|
| `coverUrl` | string | Portrait cover image (~300×400). Shown in the carousel. |
| `logoUrl` | string | Transparent PNG logo. Shown large in the center panel. |
| `backgroundUrl` | string | Full-bleed background image (1920×1080 or larger). |
| `screenshotUrls` | `string[]` | Media shown in the screenshot carousel. URLs are auto-classified — see [Media URLs](#media-urls) below. |
| `trailerYoutubeId` | string | YouTube video ID prepended to the screenshot carousel as the first item. Convenience field; for any other source put the URL directly in `screenshotUrls`. |
| `qrUrl` | string | URL encoded as a QR code in the info panel. |
| `qrLabel` | string | Short text shown above the QR code, e.g. `"Play on Steam"`. |

### Media URLs

`screenshotUrls` (and the `idleMode.playlist` under `ui`) accept any URL. The launcher classifies each one at runtime and renders the appropriate player:

| URL pattern | Rendered as | Notes |
|---|---|---|
| `youtube.com/watch?v=ID`, `youtu.be/ID`, `youtube.com/embed/ID`, `youtube.com/shorts/ID` | YouTube IFrame | In the game media view captions are auto-loaded; in idle mode the player is muted with controls hidden. |
| Anything ending in `.mp4`, `.webm`, `.mov`, `.ogg`, `.ogv` | Video.JS v10 (`background` preset) | MIME type inferred from extension. |
| Anything else | `<img>` | Treated as a still image (only useful inside `screenshotUrls`; image URLs in `idleMode.playlist` are coerced to `video/mp4` and will fail to play). |

Mix and match freely:

```yaml
screenshotUrls:
  - https://www.youtube.com/watch?v=dQw4w9WgXcQ      # gameplay video
  - game-asset://games/celeste/clip.mp4              # local clip
  - game-asset://games/celeste/screenshot1.jpg       # screenshot
  - https://example.com/screenshots/2.png            # remote screenshot
```

### Launcher types

See [game-launchers.md](game-launchers.md) for the full reference on all five launcher types (`steam`, `executable`, `proton`, `pcsx2`, `duckstation`).

---

## Game asset files

Images can be hosted remotely (any `https://` URL) or stored locally using the `game-asset://` scheme:

```
game-asset://games/<game-id>/<filename>
```

This resolves to:

```
~/.config/sidequest-launcher/games/<game-id>/<filename>
```

Recommended directory layout:

```
~/.config/sidequest-launcher/
├── config.yaml
├── help.md              ← customise the in-app Help page
└── games/
    └── celeste/
        ├── cover.jpg    ← portrait, ~300×400
        ├── logo.png     ← transparent PNG
        ├── bg.jpg       ← 1920×1080 or larger
        └── screenshot1.jpg
```

If a cover image is missing the launcher falls back to a built-in default cover.

---

## Customising the help page

The in-app Help page renders `~/.config/sidequest-launcher/help.md` as Markdown. The launcher writes a default `help.md` on first run if the file does not exist. Edit it freely to show your own instructions to users — control reminders, house rules, contact info, etc.

---

## Localisation (i18n)

The launcher ships with English (`en`), German (`de`), and French (`fr`) translations. Users choose their language in the **Settings** panel.

### Restricting available languages

Use the `ui.languages` array to limit which languages appear in the settings:

```yaml
ui:
  languages: [en, de]   # hides French from the language picker
```

If omitted, all supported languages are shown.

### Adding a new language (for contributors)

1. Copy `src/i18n/en.ts` to `src/i18n/<code>.ts` and translate all values.
2. Generate the country name file: `bun run scripts/generate-i18n-countries.ts` (it will create `src/i18n/countries-<code>.ts` automatically via `Intl.DisplayNames`).
3. Import the new locale in `src/i18n/index.ts`, add it to the `dicts` object, and extend the `Locale` type.
4. Add `{ code: '<code>', name: '<Native name>' }` to `ALL_LANGUAGES` in `src/components/SettingsMenu.tsx`.
