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

- [logging](#logging)
- [controller](#controller)
- [mqtt](#mqtt)
- [ui](#ui)
  - [Top notch](#top-notch)
  - [Idle mode](#idle-mode)
  - [Per-game playtime](#per-game-playtime)
- [runners](#runners)
- [categories](#categories)
- [games](#games)

---

## `logging`

Optional. Controls the launcher's log output. Logs are written simultaneously
to stderr (handy under `bun run tauri dev` and `journalctl --user`) and to a
file under the app data directory.

```yaml
logging:
  level: info                # error / warn / info / debug / trace
  file: ~/sidequest.log      # absolute path; defaults to <appDataDir>/sidequest-launcher.log
```

| Field | Type | Default | Description |
|---|---|---|---|
| `level` | string | `info` | Maximum log level. Standard `log` crate levels: `error`, `warn`, `info`, `debug`, `trace`. |
| `file` | string | `<appDataDir>/sidequest-launcher.log` | Path to the log file. Supports `~/` expansion. |

The level can also be overridden at startup, in this priority order:

1. CLI flag — `sidequest-launcher --log-level debug`
2. Environment variable — `SIDELAUNCHER_LOG_LEVEL=debug sidequest-launcher`
3. Standard `RUST_LOG=debug sidequest-launcher`
4. The `logging.level` value in `config.yaml`
5. Compiled-in default (`info`)

The log file path can be overridden with `--log-file <PATH>` (CLI) or the
`logging.file` config field. The directory is created automatically if it
doesn't exist; if the file can't be opened the launcher falls back to
stderr-only and prints the underlying error.

The default path on Linux resolves to:

```
~/.local/share/sidequest-launcher/sidequest-launcher.log
```

(or wherever `tauri::AppHandle::path::app_data_dir()` resolves to on your
platform — i.e. exactly the same directory that contains `config.yaml`).

---

## `controller`

Optional. Tunes how the launcher reads gamepad input.

```yaml
controller:
  deadzone: 0.2          # 0.0 – 0.99
  vibration: true        # brief rumble on every nav event
```

| Field | Type | Default | Description |
|---|---|---|---|
| `deadzone` | float | `0.2` | Stick / trigger deadzone. Analog inputs whose absolute value is below this threshold are ignored. Worn pads with a "stick drift" — where the joystick no longer returns cleanly to the centre — will generate spurious nav events with a low deadzone; bump the value (e.g. `0.35`, `0.5`) until the cabinet stops twitching. The default `0.2` is generous enough to ignore most stick wobble while still feeling responsive on a healthy pad. |
| `vibration` | bool | `true` | Whether the controller emits a brief rumble pulse on every navigation event (`nav_*`, `lb`, `rb`). The launcher reads this on startup; users can toggle it at runtime via Settings → Vibration, and that choice persists across launches in localStorage (overriding the value here). Pads without force-feedback support are silently no-ops. |

The deadzone is applied to the analog stick axes (`LeftStickX`, `LeftStickY`). The launcher currently reads the **digital** LB/RB shoulder buttons via `Button::LeftTrigger` / `RightTrigger` for category navigation, so the analog triggers (`LeftZ` / `RightZ`) don't pass through this filter at the moment — but the same configured value will apply automatically if those axes are ever wired up.

Values outside `[0.0, 0.99]` are clamped at startup so a typo can't silence the controller entirely.

---

## `mqtt`

Optional. Remove the section entirely to disable MQTT.

```yaml
mqtt:
  host: "192.168.1.100"
  port: 1883                   # optional, default 1883
  username: "user"             # optional
  password: "pass"             # optional
  machine_id: "cab-01"         # optional, defaults to system hostname
  topic_prefix: "gamestation"  # optional, default "gamestation"
  qos: 1                       # optional, 0/1/2; default 1
  discovery: false             # optional, publish Home Assistant discovery on connect
  discovery_prefix: "homeassistant"  # optional, only used when discovery: true
  allow_system_actions: true   # optional, gate restart/reboot/shutdown commands
```

| Field | Type | Default | Description |
|---|---|---|---|
| `host` | string | — | MQTT broker hostname or IP |
| `port` | integer | `1883` | MQTT broker port |
| `username` | string | — | Broker username (optional) |
| `password` | string | — | Broker password (optional) |
| `machine_id` | string | hostname | Identifier used in MQTT topics |
| `topic_prefix` | string | `gamestation` | Base topic prefix; full state topic is `<topic_prefix>/<machine_id>/state` |
| `qos` | integer | `1` | Default QoS for publishes and subscriptions (`0`/`1`/`2`) |
| `discovery` | boolean | `false` | Publish Home Assistant MQTT-Discovery configs on connect |
| `discovery_prefix` | string | `homeassistant` | Discovery topic prefix; ignored when `discovery: false` |
| `allow_system_actions` | boolean | `true` | Honour `restart`/`reboot`/`shutdown` commands received over MQTT |

See [mqtt.md](mqtt.md) for the full topic and payload reference, including LWT availability semantics, per-command topics, command-result acknowledgements, and discovery entity layout.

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
  idleMode:                     # screensaver + in-game idle handling
    idleTimeoutSecs: 0
    startDelaySecs: 0
    slideDurationSecs: 30
    bottomLabel: ""
    autoCloseCountdownSecs: 120
    postLaunchGraceSecs: 300
```

| Field | Type | Default | Description |
|---|---|---|---|
| `languages` | `string[] \| null` | `null` | Language codes to show in Settings. `null` shows all. |
| `allowVolumeControl` | boolean | `true` | Show the volume slider |
| `allowRestart` | boolean | `true` | Show the Restart (system reboot) button in the main Settings menu |
| `allowRestartLauncher` | boolean | `true` | Show the "Restart launcher" entry in the **main** Settings menu (in-process restart, not a system reboot). This is intentionally never shown in the in-game menu — restarting mid-session would lose the player's progress. |
| `allowShutdown` | boolean | `true` | Show the Shutdown system button in the main Settings menu |
| `enableProfiles` | boolean | `false` | Show profile/avatar placeholder in the top bar |
| `showClock` | boolean | `false` | Show a clock in the bottom-right corner of the footer |
| `launchDelaySecs` | integer | `5` | Seconds to count down before launching. Set to `0` to launch immediately. |
| `enablePlaytimeTracking` | boolean | `false` | Show the per-game total playtime in the **carousel info panel**. The in-game menu always shows the live playtime regardless of this flag — it is the user's single trustworthy "how long have I been playing?" surface. Persistence is unconditional; this only toggles the carousel display. |
| `notch` | object | _absent_ | Branding pill at the top of the screen. See [Top notch](#top-notch) below. |
| `idleMode` | object | _disabled_ | Idle-mode game slideshow config. See [Idle mode](#idle-mode) below. |
| `inGameMenu` | object | all `true` | Per-entry visibility flags for the in-game menu. See [In-game menu](#in-game-menu) below. |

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

`idleMode` covers two related behaviours, both gated by `idleTimeoutSecs`:

1. **No game running** → after `idleTimeoutSecs` of inactivity the launcher fades in a full-screen slideshow that cycles through the games in your `games:` list.
2. **A game is running** → after `idleTimeoutSecs` of inactivity (no controller events seen by gilrs) the launcher window is brought back to the foreground, the game is paused, and a "Still there?" prompt is shown. If the user does not react within `autoCloseCountdownSecs`, the game is auto-closed.

#### Slideshow

Any keyboard or controller input dismisses the slideshow (the input itself is swallowed — the first press just wakes the launcher, like a screensaver).

Each slide is built from one game:

- **Background** — a random pick from `screenshotUrls`. Only image URLs are eligible (YouTube and video URLs are filtered out), and a subtle Ken Burns pan/zoom plays while the slide is on screen. **Games without any image screenshots are skipped entirely** — they are not added to the slideshow rotation. `backgroundUrl` and `coverUrl` are *not* used as fallbacks.
- **Headline** — the game's `logoUrl` if present, otherwise the `title` rendered as text.
- **Credit line** — `Developed by <developer>` (or `Developed by <developer>, published by <publisher>` when the publisher is set).
- **Metadata strip** — `releaseDate`, `country` (with flag emoji), and `players`.
- **Tags** — pill chips for every entry in `tags`.
- **Description** — the first paragraph of `description` (clamped to 3 lines).
- **Bottom label** — your `bottomLabel` string is anchored to the bottom of the screen for the full duration of the slideshow (subtly pulsing).

Games are visited in a randomly-shuffled order; once the deck is exhausted it is reshuffled (the first game of the next deck never matches the last game of the previous deck, so you don't see the same screen twice in a row).

**Wake-up cooldown** — the controller / keyboard press that dismisses the slideshow is swallowed (it just wakes the launcher). For the next 500 ms after dismissal, all further input is also swallowed; this prevents a quick double-press from immediately launching a game or opening a menu.

The overlay is suppressed when there are no games configured, while a game is running, while the launcher is locked, while a game is being spawned (the brief "launching" window), and **when the station is in `only_game` mode** (the slideshow would just loop on the single allowed game). Dismissing the slideshow also drops the user back on the carousel pointing at whichever game was on screen at the moment of dismissal — handy as a passive discovery surface.

When the idle timer fires while the user has the **main settings menu**, **media browser**, **easter-egg view**, or **pre-launch countdown** open, the launcher dismisses that overlay first and then enters the slideshow. The user has clearly walked away — there's no value in pinning a stale modal to the screen until they come back.

```yaml
ui:
  idleMode:
    idleTimeoutSecs: 120          # seconds of inactivity before idle handling kicks in (0 = disabled)
    startDelaySecs: 0             # slideshow only: extra seconds the first slide stays on screen
    slideDurationSecs: 30         # slideshow only: seconds per slide
    bottomLabel: "Press any button to play"
    autoCloseCountdownSecs: 120   # in-game prompt only: seconds before the game is auto-closed
    postLaunchGraceSecs: 300      # in-game prompt only: seconds after launch during which the prompt is suppressed
```

| Field | Type | Default | Description |
|---|---|---|---|
| `idleTimeoutSecs` | integer | `0` | Seconds of inactivity before idle handling kicks in (slideshow when no game is running, "Still there?" prompt while a game is running). `0` disables idle handling entirely. |
| `startDelaySecs` | integer | `0` | Slideshow only — extra seconds the very first slide stays on screen before the normal per-slide rotation kicks in. Useful if you want the cabinet to "settle" before the first game appears. |
| `slideDurationSecs` | integer | `30` | Slideshow only — seconds each slide stays on screen before advancing to the next. Minimum effective value is `1`. |
| `bottomLabel` | string | `""` | Slideshow only — constant text rendered at the bottom of every slide. Empty string hides the label. Common values: `"Press any button to play"`, `"Touch a controller to start"`. |
| `autoCloseCountdownSecs` | integer | `120` | In-game prompt only — seconds the "Still there?" countdown waits for input before auto-closing the running game. The countdown is rendered as `"Auto closing in XXX…"`. |
| `postLaunchGraceSecs` | integer | `300` | In-game prompt only — grace period in seconds after a game starts during which the prompt is suppressed. Prevents long loading / splash screens from being mistaken for inactivity. Set to `0` to disable the grace. |

#### In-game idle prompt

When a game is running and no controller input is seen for `idleTimeoutSecs`, the launcher pauses the game (SIGSTOP), brings its window back to the foreground, and renders the **same dialog** that the in-game menu's "Exit game" entry shows. The two buttons are:

- **Close Game** (left, danger-tinted)
- **Return to Game** (right, pre-selected)

The idle variant additionally shows an `Auto closing in XXX…` countdown that ticks down each second; when it reaches zero the game is auto-closed, exactly as if the user had picked "Close Game". The user can dismiss the prompt with `B` or by selecting "Return to Game", which sends `SIGCONT` to the game and raises the game window back to the foreground. The shared component lives in `src/components/ExitGameDialog.tsx`.

When the prompt closes the game (auto-close *or* user-confirmed "Close Game"), the launcher skips the usual post-game input bump and re-arms the slideshow immediately — so the next thing on screen is the game slideshow rather than the menu, until someone interacts with a controller or keyboard.

The same `lastInput` timestamp drives both behaviours — `gilrs` reads `/dev/input` system-wide, so any controller activity (including in-game button presses) keeps resetting the timer. Only periods of true inactivity trip the prompt.

For `postLaunchGraceSecs` after the game's `game_started` event, the in-game prompt is suppressed entirely so the long initial loading screens of console emulators or Steam launches don't trip the auto-close before the player has touched the pad.

**The prompt also fires when the in-game menu is open.** A common pattern is "user presses Guide to pause, then walks away" — that's exactly the situation where auto-close is most useful. The prompt layers on top of the menu; if the user picks "Return to Game" while the menu was already up, the launcher leaves the game paused and drops the user back on the menu (rather than throwing them into the running game). Picking "Close Game" works the same way it does from gameplay.

**Any input on the prompt cancels the running countdown.** The dialog stays mounted; the "Still there?" heading and the unsaved-progress warning remain visible (the same warning the explicit Exit Game confirmation uses), only the live `Auto closing in N…` line disappears. The dialog visually identifies as the idle prompt all the way through, just without time pressure. The countdown only re-arms (from `autoCloseCountdownSecs`, fresh) if the user goes idle again for `idleTimeoutSecs` while the prompt is still up.

**The right-hand button label tracks where the prompt came from.** It reads "Return to game" when the prompt fired from gameplay, and "Return to menu" when it fired with the in-game menu already up — matching what actually happens when the user picks it (the launcher resumes the game in the first case and keeps it paused on the menu in the second).

### In-game menu

The in-game menu is the modal that opens when the user presses Guide /
Start while a game is running. It always offers two entries — **Resume
game** (top, default focus) and **Exit game** (bottom, danger-tinted) — and
three optional entries between them, each toggle-able via config:

```yaml
ui:
  inGameMenu:
    showSettings: true
    showHelp: true
    showAboutGame: true
```

| Field | Type | Default | Description |
|---|---|---|---|
| `showSettings` | boolean | `true` | Show the "Settings" entry (opens the main Settings panel layered over the playing view; closes back to the in-game menu). |
| `showHelp` | boolean | `true` | Show the "Help" entry. The help text comes from the running game's `helpMd` field if set, otherwise from the launcher-wide `help.md`. |
| `showAboutGame` | boolean | `true` | Show the "About game" entry, which renders the game's metadata + description. |

**Launcher-wide controls (Restart launcher, Restart PC, Shutdown PC) are
intentionally never exposed in the in-game menu** — restarting the launcher
or rebooting the cabinet mid-session would lose the player's progress. They
live in the main Settings menu, and even there they are suppressed while a
game is running.

The in-game menu also always shows the **live playtime** (persistent total
plus the current session, ticking every second) regardless of the
`enablePlaytimeTracking` flag.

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
| `helpMd` | string | Per-game help text in Markdown. Surfaced in the **in-game menu → Help**; falls back to the general launcher help (`help.md` in the app data directory) when this is absent or blank. Use it for control hints that only apply to one game ("Press X to drift", emulator-specific quirks, etc.). |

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

`screenshotUrls` accepts any URL. The launcher classifies each one at runtime and renders the appropriate player:

| URL pattern | Rendered as | Notes |
|---|---|---|
| `youtube.com/watch?v=ID`, `youtu.be/ID`, `youtube.com/embed/ID`, `youtube.com/shorts/ID` | YouTube IFrame | In the in-game media viewer, captions are auto-loaded. |
| Anything ending in `.mp4`, `.webm`, `.mov`, `.ogg`, `.ogv` | Video.JS v10 (`background` preset) | MIME type inferred from extension. |
| Anything else | `<img>` | Treated as a still image. |

The idle slideshow only ever renders still images — it picks one of `screenshotUrls`, `backgroundUrl`, or `coverUrl` per slide and loads it through a plain `<img>` tag, so video URLs in `screenshotUrls` are skipped for idle purposes (they still play normally in the in-game media viewer).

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
