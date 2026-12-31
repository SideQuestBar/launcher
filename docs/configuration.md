# Configuration Reference

The launcher reads its configuration from:

```
~/.local/share/bar.side-quest.launcher/config.yaml
```

Copy the bundled example to get started:

```bash
cp config.yaml.example ~/.local/share/bar.side-quest.launcher/config.yaml
```

In **development** builds the launcher first looks for `config.yaml` in the project root (its working directory, or the parent of `src-tauri/`, where `tauri dev` starts it), which makes it easy to iterate without touching your production config.

To load another file, start the launcher with `--config <PATH>` (or `--config=<PATH>`); a relative path is resolved against the working directory. It takes precedence over both locations above, in every build. The file is never created: if it is missing or invalid the launcher exits and writes `config.error.txt` to the app data directory. Game packages are then read from `games/` next to that file, while everything else (logs, playtime, memory cards, remote-management state) stays in the app data directory.

`config.yaml` only holds launcher-wide settings. **Games are not listed in it**: every game is a package folder in `games/` next to the config file that was loaded (`~/.local/share/bar.side-quest.launcher/games/`, or `./games/` alongside a dev `./config.yaml`). The package format - `manifest.yaml`, images, `help.md` - is specified in [game-packages.md](game-packages.md). The config's [`categories`](#categories) decide which installed games appear in the carousel and in which tabs.

---

## Sections

- [logging](#logging)
- [controller](#controller)
- [updater](#auto-updates)
- [systemUpdates](#systemupdates)
- [autostart](#autostart)
- [mqtt](#mqtt)
- [remote](#remote)
- [ui](#ui)
  - [Top notch](#top-notch)
  - [Idle mode](#idle-mode)
  - [Per-game playtime](#per-game-playtime)
- [runners](#runners)
- [categories](#categories)
- [Games](#games)

---

## `logging`

Optional. Controls the launcher's log output. Logging runs through
[`tauri-plugin-log`](https://v2.tauri.app/plugin/logging/) so both Rust
backend code (`log::info!()`) and SolidJS frontend code (`log.info()`) end
up in the same pipeline: stderr (handy under `bun run tauri dev` and
`journalctl --user`) and a file under the app data directory. Frontend log
lines are tagged with `webview` in the `target` field, e.g.:

```
2026-05-22 14:05:33.281 [INFO] webview: notify_selected_game failed: …
2026-05-22 14:05:33.282 [INFO] sidequest_launcher_lib::mqtt: connected to broker
```

```yaml
logging:
  level: info                # error / warn / info / debug / trace
  file: ~/sidequest.log      # base path; the launcher appends -YYYYMMDD-HHMMSS
  retentionDays: 7           # delete older log files on launch (0 = keep forever)
```

| Field | Type | Default | Description |
|---|---|---|---|
| `level` | string | `info` | Maximum log level. Standard `log` crate levels: `error`, `warn`, `info`, `debug`, `trace`. |
| `file` | string | `<appDataDir>/sidequest-launcher.log` | **Base** path for the log file. The launcher creates one file per launch and appends `-YYYYMMDD-HHMMSS` to the stem before the extension. Supports `~/` expansion; a relative path resolves against the working directory the launcher was started from. |
| `retentionDays` | integer | `7` | On every launch, log files the launcher itself wrote - `<stem>-YYYYMMDD-HHMMSS.log` next to `file`, plus the legacy un-timestamped `<stem>.log` - whose mtime is older than this are deleted. Set to `0` to disable pruning. |

Pruning only ever matches that exact timestamp shape, so pointing
`logging.file` at, say, `~/backup.log` will not put your own
`~/backup-2024.log` at risk. A file whose mtime can't be read is skipped
rather than deleted.

The level can also be overridden at startup, in this priority order:

1. CLI flag - `sidequest-launcher --log-level debug`
2. Environment variable - `SIDELAUNCHER_LOG_LEVEL=debug sidequest-launcher`
3. Standard `RUST_LOG=debug sidequest-launcher`
4. The `logging.level` value in `config.yaml`
5. Compiled-in default (`info`)

Each override must be a bare level (`off`, `error`, `warn`, `info`, `debug`,
`trace`). The per-module env-filter syntax (`RUST_LOG=info,hyper=warn`) is
**not** supported: such a value is ignored with a warning on stderr and the
next source in the list wins, so an explicit `logging.level` in
`config.yaml` is never silently downgraded by an env var.

The log file path can be overridden with `--log-file <PATH>` (CLI) or the
`logging.file` config field. The directory is created automatically if it
doesn't exist. If the file can't be written there, the launcher uses the default
location below instead and logs the reason as an error; if that can't be written
either, it logs to stderr only. Both `--log-level` and `--log-file` require a
value - `--log-level --log-file /tmp/x.log` warns and ignores the level rather
than eating the next flag.

The default location on Linux is the app data directory:

```
~/.local/share/bar.side-quest.launcher/sidequest-launcher-<timestamp>.log
```

(or wherever `tauri::AppHandle::path::app_data_dir()` resolves to on your
platform - i.e. exactly the same directory that contains `config.yaml`).
Each launch writes to its own file; the prune step runs once at startup
and removes earlier files that have aged out. The output of the games ends up in
it too: a file that reaches 64 MB is deleted and started over, so that it can't
fill the disk.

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
| `deadzone` | float | `0.2` | Stick / trigger deadzone. Analog inputs whose absolute value is below this threshold are ignored. Worn pads with a "stick drift" - where the joystick no longer returns cleanly to the centre - will generate spurious nav events with a low deadzone; bump the value (e.g. `0.35`, `0.5`) until the cabinet stops twitching. The default `0.2` is generous enough to ignore most stick wobble while still feeling responsive on a healthy pad. A direction held for more than 2 minutes is taken for a stuck stick: it no longer moves the selection or counts as activity, so the slideshow, the "Still there?" prompt and the automatic sign-out keep working. |
| `vibration` | bool | `true` | Whether the controller emits a brief rumble pulse on every navigation event (`nav_*`, `lb`, `rb`). The launcher reads this on startup; users can toggle it at runtime via Settings → Vibration, and that choice persists across launches in localStorage (overriding the value here). Pads without force-feedback support are silently no-ops. |

The deadzone is applied to the analog stick axes (`LeftStickX`, `LeftStickY`). The launcher currently reads the **digital** LB/RB shoulder buttons via `Button::LeftTrigger` / `RightTrigger` for category navigation, so the analog triggers (`LeftZ` / `RightZ`) don't pass through this filter at the moment - but the same configured value will apply automatically if those axes are ever wired up.

Values outside `[0.0, 0.99]` are clamped at startup so a typo can't silence the controller entirely.

---

## Auto-updates

Optional. Off by default. The launcher embeds
[`tauri-plugin-updater`](https://v2.tauri.app/plugin/updater/) and can pull
new versions from the GitHub releases on this repo when the `updater.enabled`
flag is `true`.

```yaml
updater:
  enabled: false               # set true to enable the boot-time check
  channel: stable              # "stable" or "prerelease"
  checkDelaySecs: 30           # seconds to wait after launch before checking
```

| Field | Type | Default | Description |
|---|---|---|---|
| `enabled` | bool | `false` | When true, the launcher checks for an update `checkDelaySecs` seconds after boot and, if one is available, downloads + applies it and relaunches. |
| `channel` | string | `stable` | `stable` follows the `v*.*.*` releases; `prerelease` follows the rolling `rolling-prerelease` tag the master CI publishes on every push. |
| `checkDelaySecs` | int | `30` | Delay before the first check. Keeps the boot path free of network I/O while the carousel paints. |

An update never interrupts a session. If a game is running or starting, or a web
page is open (`open_url`), when the check fires, the launcher logs the available
version and skips the update entirely - it is retried on the next start. If a
game is launched *during* the download, the install still completes but the
relaunch is skipped, so the new version takes effect the next time the launcher
starts instead of killing the player's session and orphaning the game process.

The new AppImage is written next to the installed one and takes its place in one
step once it is complete, so a power cut during an update leaves a launcher that
starts. The cabinet's user must be able to write in that folder (`~/.local/bin`
is fine), and it needs room for a second copy.

Whatever `enabled` says, a check or an installation can be asked for over
MQTT: [`cmd/check_launcher_update` and `cmd/launcher_update`](mqtt.md), on the
same `channel`. An installation asked for that way never relaunches: the new
version runs after `cmd/restart` or the next start. A remotely managed station
reports what it found, the download's progress and the version waiting for a
restart to the platform.

### How releases are published

Two GitHub Actions workflows feed the updater (see
[`.github/workflows/release.yml`](../.github/workflows/release.yml) and
[`.github/workflows/release-prerelease.yml`](../.github/workflows/release-prerelease.yml)):

- **Stable** - on a `v*.*.*` tag push, the workflow builds + signs the
  AppImage, generates a `latest.json` manifest, and uploads everything to a
  GitHub release. The updater fetches
  `https://github.com/SideQuestBar/launcher/releases/latest/download/latest.json`
  (GitHub auto-resolves `releases/latest` to the most recent non-prerelease
  release).
- **Pre-release** - on every push to `master`, the workflow publishes both
  a timestamped `prerelease-<sha>` release **and** a fixed
  `rolling-prerelease` release that always holds the latest pre-release.
  The updater on the `prerelease` channel fetches
  `https://github.com/SideQuestBar/launcher/releases/download/rolling-prerelease/latest.json`,
  so the URL stays stable while the underlying commit rotates. These builds are
  versioned `X.Y.Z-prerelease.<run number>`, `X.Y.Z` being the patch after the
  last release: newer than that release, older than the next one.

The updater runs in **both dev and release builds** - the only gate is the
`updater.enabled` config flag. With `enabled: false` (the default) no check
runs unless one is asked for over MQTT, so a missing public key won't break the dev loop.

### Signing keys (one-off setup)

The updater verifies every downloaded AppImage against the public key
embedded in `src-tauri/tauri.conf.json` under `plugins.updater.pubkey`. The
matching private key signs the AppImage at build time and is provided to CI
via GitHub repo secrets.

1. **Generate a keypair** (do this once, on a trusted machine - losing it
   means existing cabinets can no longer upgrade):
   ```bash
   bun tauri signer generate -w ~/.tauri/sidequest.key
   ```
   You'll be prompted for a password. Pick something memorable but
   non-trivial - it can't be recovered.

2. **Public key**: paste the contents of `~/.tauri/sidequest.key.pub` (or
   whatever path you used) into `src-tauri/tauri.conf.json`:
   ```json
   "plugins": {
     "updater": {
       "pubkey": "<base64 public key here>",
       "endpoints": ["https://github.com/SideQuestBar/launcher/releases/latest/download/latest.json"]
     }
   }
   ```

3. **Private key + password as GitHub secrets**: in repo settings →
   *Secrets and variables* → *Actions*, add:
   - `TAURI_SIGNING_PRIVATE_KEY` - the base64 contents of
     `~/.tauri/sidequest.key` (the private key, not the public one).
   - `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` - the password you typed when
     generating the keypair.

   Both workflows reference these secrets via `env:` blocks. A run without
   them will fail at the build step with a clear error from `tauri build`.

4. **Verify**: push a `vX.Y.Z` tag (or a commit to `master` for a
   pre-release) and check the resulting release. It should contain three
   files: `<name>.AppImage`, `<name>.AppImage.sig`, and `latest.json`. If
   any of those are missing, the signing step didn't run - check the
   workflow logs for `Signature file ... not found`.

---

## `systemUpdates`

Optional. Off by default. Counts - and with `mode: auto` installs - the pending updates of the operating system (CachyOS / Arch, Fedora, Debian / Ubuntu). Installing needs `scripts/system-updates.sh` set up once on the machine, and restarts it.

```yaml
systemUpdates:
  mode: auto                   # "off", "notify" or "auto"
  days: [mon, tue, wed, thu]   # default: every day
  from: "04:00"
  to: "07:00"
  checkIntervalHours: 6
```

See [system-updates.md](system-updates.md) for the fields, what happens during an update, and the risks.

---

## `autostart`

Optional. Off by default. When enabled, the launcher registers an XDG
autostart entry under `~/.config/autostart/` so it comes up on user login.
The launcher reconciles the on-disk state with this section on every boot,
so flipping `enabled` and restarting is enough to add or remove the entry -
no manual cleanup needed. The same applies to `args`: if the entry's `Exec=`
line no longer matches the configured list, the launcher rewrites the entry
on the next start. An entry whose AppImage was deleted is rewritten for the one
that is running.

```yaml
autostart:
  enabled: false
  args: ["--log-level=info"]  # extra args appended to the .desktop Exec= line
```

| Field | Type | Default | Description |
|---|---|---|---|
| `enabled` | bool | `false` | Register the `.desktop` entry when true, remove it when false. |
| `args` | string list | `[]` | Args appended to the `Exec=` line of the autostart entry. Use e.g. `["--log-level=info"]` to lock the cabinet at info-level logs regardless of env vars. Changing the list and restarting once rewrites the entry. |

The plugin uses the `tauri_plugin_autostart::MacosLauncher::LaunchAgent`
back-end on macOS, but the project's compile-time `cfg(target_os = "linux")`
guard means cabinets only ever exercise the XDG path. The `.desktop` file
is removed cleanly when you uninstall the AppImage - or, if you want to
disable autostart without rebuilding, flip `enabled` and restart once.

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
  allow_system_actions: false  # optional, honour restart/reboot/shutdown commands (default false)
  tls:                         # optional, TLS for the broker connection
    enabled: true              # switch `port` too (brokers conventionally use 8883)
    ca_cert: ~/certs/mqtt-ca.pem  # optional, PEM CA bundle used to verify the broker; default the system's CAs
```

| Field | Type | Default | Description |
|---|---|---|---|
| `host` | string | - | MQTT broker hostname or IP |
| `port` | integer | `1883` | MQTT broker port |
| `username` | string | - | Broker username (optional) |
| `password` | string | - | Broker password (optional). Keep the file private (`chmod 600 config.yaml`): the launcher logs a warning at startup when a config holding a password is readable by other users |
| `machine_id` | string | hostname | Identifier used in MQTT topics |
| `topic_prefix` | string | `gamestation` | Base topic prefix; full state topic is `<topic_prefix>/<machine_id>/state` |
| `qos` | integer | `1` | Default QoS for publishes and subscriptions (`0`/`1`/`2`) |
| `discovery` | boolean | `false` | Publish Home Assistant MQTT-Discovery configs on connect |
| `discovery_prefix` | string | `homeassistant` | Discovery topic prefix; ignored when `discovery: false` |
| `allow_system_actions` | boolean | `false` | Honour `restart`/`reboot`/`shutdown` commands received over MQTT. Opt-in: enabling it hands power control to every broker account |
| `tls.enabled` | boolean | `false` | Enable TLS for the broker connection |
| `tls.ca_cert` | string | - | Path to a PEM CA certificate/bundle used to verify the broker, e.g. your local Mosquitto CA. Without it, the broker is verified with the CAs the system trusts. MQTT is disabled rather than falling back to plain TCP when the file can't be read or, without one, the system has no CA certificates (package `ca-certificates`) |

See [mqtt.md](mqtt.md) for the full topic and payload reference, including LWT availability semantics, per-command topics, command-result acknowledgements, and discovery entity layout.

---

## `remote`

Optional, off by default. Remote management is a SideQuest-only feature that connects the cabinet to the SideQuest Launcher Web platform. That platform is not open source, so the section is not documented here; SideQuest operators find the setup guide with the platform. Leave the section out: with it absent or `enabled: false` the launcher makes no network calls for it and writes none of its files.

While it is on, the launcher also tells the platform how its own screens are used, for the operator's statistics: sums per hour of how often something happened (a visit after the slideshow, a category or a game's page opened, a game started, the sign-in panel opened and left, the in-game menu, "Exit game?" answered…). These are counts only: they never say who was at the cabinet, also when a player is signed in, and nothing typed or chosen by a person is in them. They are not collected at all without remote management.

Its `player` subsection (also off by default) lets players sign in on the cabinet with their SideQuest account by scanning a QR code. While it is on, the **View** button opens the sign-in panel and the **right trigger** marks the selected game as a favourite (a Favourites tab appears first in the carousel); the controller **Share** button and **Print Screen** take screenshots of the running game (a notification over the game confirms it, or asks a guest to sign in first - nothing is captured for guests), and PS1 / PS2 games with a `personal-save` launch option offer the signed-in player three memory-card slots of their own (see [Memory cards](game-packages.md#memory-cards)). Guests - nobody signed in - see none of this and play on the cabinet's shared memory cards.

---

## `ui`

All fields are optional. The entire section can be omitted.

```yaml
ui:
  language: en                  # UI language: en, de or fr
  allowVolumeControl: true      # show volume slider in Settings
  allowRestart: true            # show Restart option
  allowRestartLauncher: true    # show "Restart launcher" entry in the main menu
  allowShutdown: true           # show Shutdown option
  enableProfiles: false         # reserved for a future profiles feature (no-op today)
  showClock: false              # show a clock in the bottom-right corner
  timeFormat: "24h"             # "24h" (default) or "12h" - only used when showClock is true
  uiScale: 1.0                  # global UI scale multiplier (clamped 0.5–2.0)
  launchDelaySecs: 5            # countdown seconds before launch (0 to disable)
  enablePlaytimeTracking: false # display per-game playtime totals
  softwareRendering: false      # draw the UI on the CPU (only if the window stays blank)
  inGameMenu:                   # per-entry toggles for the in-game (Guide) menu
    showSettings: true
    showHelp: true
    showAboutGame: true
  notch:                        # optional branding pill at the top of the screen
    image: app-asset://logo.png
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
| `language` | string | `en` | UI language: `en`, `de` or `fr` (unknown codes fall back to `en`). There is no language picker in the launcher - pick the language your game content is written in. See [Localisation](#localisation-i18n). |
| `allowVolumeControl` | boolean | `true` | Show the volume slider |
| `allowRestart` | boolean | `true` | Show the Restart (system reboot) button in the main Settings menu. Hidden while the launcher is restricted to a game or category over MQTT, which a restart would lift. |
| `allowRestartLauncher` | boolean | `true` | Show the "Restart launcher" entry in the **main** Settings menu (in-process restart, not a system reboot). This is intentionally never shown in the in-game menu - restarting mid-session would lose the player's progress - and hidden under a restriction like `allowRestart`. |
| `allowShutdown` | boolean | `true` | Show the Shutdown system button in the main Settings menu |
| `enableProfiles` | boolean | `false` | Reserved for a future profiles feature - currently parsed but not consumed by any UI |
| `showClock` | boolean | `false` | Show a clock in the bottom-right corner of the footer |
| `timeFormat` | `"24h" \| "12h"` | `"24h"` | Clock format when `showClock` is `true` |
| `uiScale` | number | `1.0` | Global UI scale multiplier, clamped to `0.5`–`2.0`. Lower = smaller. |
| `launchDelaySecs` | integer | `5` | Seconds to count down before launching. Set to `0` to launch immediately. |
| `enablePlaytimeTracking` | boolean | `false` | Show the per-game total playtime in the **carousel info panel**. The in-game menu always shows the live playtime regardless of this flag - it is the user's single trustworthy "how long have I been playing?" surface. Persistence is unconditional; this only toggles the carousel display. |
| `softwareRendering` | boolean | `false` | Draw the launcher on the CPU instead of the GPU (sets `WEBKIT_DISABLE_DMABUF_RENDERER=1` for the webview). Only turn it on if the launcher window stays blank with your GPU driver: the UI cannot hold 60 fps in this mode. Applied at the next launcher start. |
| `inGameMenu` | object | all `true` | Per-entry visibility flags for the in-game menu. See [In-game menu](#in-game-menu) below. |
| `notch` | object | _absent_ | Branding pill at the top of the screen. See [Top notch](#top-notch) below. |
| `idleMode` | object | _disabled_ | Idle-mode game slideshow config. See [Idle mode](#idle-mode) below. |

### In-game menu

The in-game menu opens when the user presses Guide while a game is running (on
a controller without a Guide button: Start, which otherwise belongs to the
game). On the left it says what was started and who is playing, around the
entries: **Resume game** (default focus), **Restart game** for a launch option
that is `restartable` (see [Restarting](game-packages.md#restarting)),
**Settings** and **Close Game**. On the right are tabs, switched with LB / RB
and scrolled with the right stick: **Controls & help**, **Leaderboard** (when
the launch option has one) and **About game**. Settings and two of the tabs can
be left out:

```yaml
ui:
  inGameMenu:
    showSettings: true   # access launcher Settings without quitting the game
    showHelp: true       # the game's controller layout + help.md, otherwise the global help
    showAboutGame: true  # title, year, players, full description
```

| Field | Type | Default | Description |
|---|---|---|---|
| `showSettings` | boolean | `true` | Show the "Settings" entry (opens the main Settings panel layered over the playing view; closes back to the in-game menu). |
| `showHelp` | boolean | `true` | Show the "Controls & help" tab, the first one. It shows the running game's controller layout (`controllerLayout` in its manifest), for PS1 / PS2 games where the PlayStation buttons are on an Xbox controller, and its `help.md`; only when there is none of them does it fall back to the launcher-wide `help.md`. |
| `showAboutGame` | boolean | `true` | Show the "About game" tab: the game's metadata + description. |

**Launcher-wide controls (Restart launcher, Restart PC, Shutdown PC) are
intentionally never exposed in the in-game menu** - restarting the launcher
or rebooting the cabinet mid-session would lose the player's progress. They
live in the main Settings menu, and even there they are suppressed while a
game is running.

The in-game menu always shows the time played, regardless of the
`enablePlaytimeTracking` flag: this session, and either the signed-in player's
own time on the game on every station or, for a guest, the time on this one.

### Top notch

When `notch` is present and at least one of `image` or `text` is set, a small frosted-glass pill is rendered at the top-centre of the screen. It sits above the main UI but below full-screen overlays (game running, lock, etc.).

```yaml
ui:
  notch:
    image: app-asset://logo.png   # `app-asset://` resolves under the appdata root
    text: "My Arcade"             # short label; omit if you only want an image
```

| Field | Type | Description |
|---|---|---|
| `image` | string | URL to an image or logo rendered inside the notch. Supports `app-asset://`, `game-asset://`, `https://`, and any URL accepted elsewhere in the config. |
| `text` | string | Short text label rendered next to the image. |

Both fields are optional - set one or both. Omit the entire `notch` key (or set it to `null`) to hide the notch entirely.

> **`app-asset://` vs. `game-asset://`** - `app-asset://logo.png` resolves to `<appDataDir>/logo.png` (alongside `config.yaml`); `game-asset://games/<id>/cover.jpg` resolves to `games/<id>/cover.jpg` in the games folder next to the loaded config. Use `app-asset://` for launcher-wide branding; `game-asset://` URLs are generated by the launcher for package images, but you can also point the notch at one. Both schemes only serve media files (`png`, `jpg`/`jpeg`, `gif`, `webp`, `avif`, `bmp`, `svg`); anything else under the appdata dir - including `config.yaml` and the log files - is refused.

### Idle mode

`idleMode` covers two related behaviours, both gated by `idleTimeoutSecs`:

1. **No game running** → after `idleTimeoutSecs` of inactivity the launcher fades in a full-screen slideshow that cycles through the games listed in your categories (only the locked category's games while one is locked over MQTT).
2. **A game is running** → after `idleTimeoutSecs` of inactivity (no controller events seen by gilrs) the launcher window is brought back to the foreground, the game is paused, and a "Still there?" prompt is shown. If the user does not react within `autoCloseCountdownSecs`, the game is auto-closed.

#### Slideshow

Any keyboard or controller input dismisses the slideshow (the input itself is swallowed - the first press just wakes the launcher, like a screensaver).

Each slide is built from one game:

- **Background** - a random pick from the package's `screenshots/` folder, with a subtle Ken Burns pan/zoom while the slide is on screen. **Games without screenshots are skipped entirely** - they are not added to the slideshow rotation. `background.jpg` and `cover.jpg` are *not* used as fallbacks.
- **Headline** - the game's `logo.png` if present, otherwise the `title` rendered as text.
- **Credit line** - `Developed by <developer>` (or `Developed by <developer>, published by <publisher>` when the publisher is set).
- **Metadata strip** - `releaseDate`, `country` (with flag emoji), and `players`.
- **Tags** - pill chips for every entry in `tags`.
- **Description** - the first paragraph of `description` (clamped to 3 lines).
- **Bottom label** - your `bottomLabel` string is anchored to the bottom of the screen for the full duration of the slideshow (subtly pulsing).

Games are visited in a randomly-shuffled order; once the deck is exhausted it is reshuffled (the first game of the next deck never matches the last game of the previous deck, so you don't see the same screen twice in a row).

**Wake-up cooldown** - the controller / keyboard press that dismisses the slideshow is swallowed (it just wakes the launcher). For the next 500 ms after dismissal, all further input is also swallowed; this prevents a quick double-press from immediately launching a game or opening a menu.

The overlay is suppressed when there are no games configured, while a game is running, while the launcher is locked (unlocking starts the time anew, for the in-game prompt too), while a game is being spawned (the brief "launching" window), and **when the station is in `only_game` mode** (the slideshow would just loop on the single allowed game). Dismissing the slideshow also drops the user back on the carousel pointing at whichever game was on screen at the moment of dismissal - handy as a passive discovery surface.

When the idle timer fires while the user has the **main settings menu**, the **player panel**, or a **pre-launch countdown** open, the launcher dismisses that overlay first and then enters the slideshow. The user has clearly walked away - there's no value in pinning a stale modal to the screen until they come back. While nobody is signed in, the player panel gets at least 5 minutes: signing in happens on the phone, without any input on the cabinet. The **media browser** and the **easter-egg view** hold the slideshow back until they are closed, because looking at them doesn't take input the launcher would notice.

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
| `startDelaySecs` | integer | `0` | Slideshow only - extra seconds the very first slide stays on screen before the normal per-slide rotation kicks in. Useful if you want the cabinet to "settle" before the first game appears. |
| `slideDurationSecs` | integer | `30` | Slideshow only - seconds each slide stays on screen before advancing to the next. Minimum effective value is `1`. |
| `bottomLabel` | string | `""` | Slideshow only - constant text rendered at the bottom of every slide. Empty string hides the label. Common values: `"Press any button to play"`, `"Touch a controller to start"`. |
| `autoCloseCountdownSecs` | integer | `120` | In-game prompt only - seconds the "Still there?" countdown waits for input before auto-closing the running game. The countdown is rendered as `"Auto closing in XXX…"`. |
| `postLaunchGraceSecs` | integer | `300` | In-game prompt only - grace period in seconds after a game starts during which the prompt is suppressed. Prevents long loading / splash screens from being mistaken for inactivity. Set to `0` to disable the grace. |

#### In-game idle prompt

When a game is running and no controller input is seen for `idleTimeoutSecs`, the launcher pauses the game (SIGSTOP), brings its window back to the foreground, and renders the **same dialog** that the in-game menu's "Close Game" entry shows. The two buttons are:

- **Close Game** (left, danger-tinted)
- **Return to Game** (right, pre-selected)

The idle variant additionally shows an `Auto closing in XXX…` countdown that ticks down each second; when it reaches zero the game is closed. The user can dismiss the prompt with `B` or by selecting "Return to Game", which sends `SIGCONT` to the game and raises the game window back to the foreground. The shared component lives in `src/components/ExitGameDialog.tsx`.

When the countdown closes the game, the launcher skips the usual post-game input bump and re-arms the slideshow immediately - so the next thing on screen is the game slideshow rather than the menu, until someone interacts with a controller or keyboard. After a "Close Game" somebody picked, the menu stays as it does after any other game.

The same `lastInput` timestamp drives both behaviours - `gilrs` reads `/dev/input` system-wide, so any controller activity (including in-game button presses) keeps resetting the timer. Only periods of true inactivity trip the prompt.

For `postLaunchGraceSecs` after the game's `game_started` event, the in-game prompt is suppressed entirely so the long initial loading screens of console emulators or Steam launches don't trip the auto-close before the player has touched the pad.

**The prompt also fires when the in-game menu is open.** A common pattern is "user presses Guide to pause, then walks away" - that's exactly the situation where auto-close is most useful. The prompt layers on top of the menu; if the user picks "Return to Game" while the menu was already up, the launcher leaves the game paused and drops the user back on the menu (rather than throwing them into the running game). Picking "Close Game" works the same way it does from gameplay. An "Close Game?" or "Restart game?" question nobody answered is replaced by the prompt.

**Any input on the prompt cancels the running countdown.** The dialog stays mounted; the "Still there?" heading and the unsaved-progress warning remain visible (the same warning the explicit Exit Game confirmation uses), only the live `Auto closing in N…` line disappears. The dialog visually identifies as the idle prompt all the way through, just without time pressure. The countdown only re-arms (from `autoCloseCountdownSecs`, fresh) if the user goes idle again for `idleTimeoutSecs` while the prompt is still up.

**The right-hand button label tracks where the prompt came from.** It reads "Return to game" when the prompt fired from gameplay, and "Return to menu" when it fired with the in-game menu already up - matching what actually happens when the user picks it (the launcher resumes the game in the first case and keeps it paused on the menu in the second).

### Per-game playtime

The launcher records elapsed seconds for every game launch and accumulates the total per game id. Totals are persisted to:

```
~/.local/share/bar.side-quest.launcher/playtime.json
```

The file is a flat `{ game_id: total_seconds }` map written atomically (temp file + rename). Tracking is always on; the `enablePlaytimeTracking` flag only controls whether the total is shown in the info panel. This means users who later opt in to the display already see meaningful numbers.

A missing or malformed `playtime.json` is logged and replaced with an empty store on the next save - playtime data loss never blocks launcher startup.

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
| `appImage` | `pcsx2-qt` | Path to the PCSX2 binary or AppImage. The example path is illustrative - replace with whatever works on your distro. |
| `defaultArgs` | `["-bigpicture", "-fullscreen"]` | Args passed to PCSX2 for every game (overridden per-game by `extraArgs`) |
| `settingsIni` | `~/.config/PCSX2/inis/PCSX2.ini` | PCSX2's settings file. For a launch on a preset or a player's memory cards its `[Folders] MemoryCards` line is pointed at those cards and put back afterwards ([Memory cards](game-packages.md#memory-cards)); nothing else in the file is touched. Flatpak: `~/.var/app/net.pcsx2.PCSX2/config/PCSX2/inis/PCSX2.ini`. |

### `runners.duckstation`

```yaml
runners:
  duckstation:
    appImage: ~/.local/bin/DuckStation.AppImage
    defaultArgs:
      - "-batch"
      - "-fullscreen"
```

| Field | Default | Description |
|---|---|---|
| `appImage` | `duckstation-qt` | Path to the DuckStation binary or AppImage. The example path is illustrative. |
| `defaultArgs` | `["-batch", "-fullscreen"]` | Args passed to DuckStation for every game (overridden per-game by `extraArgs`). `-batch` makes DuckStation exit when the game powers off so the launcher regains focus. |
| `settingsIni` | `~/.local/share/duckstation/settings.ini` | DuckStation's settings file (`[MemoryCards] Directory`, as for PCSX2). Flatpak: `~/.var/app/org.duckstation.DuckStation/data/duckstation/settings.ini`. |

---

## `categories`

Defines the category tabs shown in the carousel, in display order, and which games each one contains.

```yaml
categories:
  - label: Platformers
    games: [celeste, hollow-knight]
  - id: party                 # optional - defaults to a slug of the label
    label: Party games
    games: [overcooked2, towerfall, celeste]
  - label: PlayStation 2
    games: [thps4, ico]
    launchOptions:
      thps4: [1]              # here THPS4 only offers its 1st launch option
  - label: Challenges
    games: [thps4]
    launchOptions:
      thps4: [alcatraz, 3]    # and here only the one with `id: alcatraz` and its 3rd
```

| Field | Type | Required | Description |
|---|---|---|---|
| `label` | string | yes | Display name shown in the category tab bar |
| `games` | `string[]` | no | Game ids (package folder names under `games/`), in carousel order |
| `id` | string | no | Stable identifier used by the MQTT `lock_category` action. Defaults to a slug of `label` (`"Party games"` → `party-games`). Set it explicitly if you rename labels but want automations to keep working. |
| `launchOptions` | map of game id → list of ids or numbers | no | The [launch options](game-packages.md#launch-options-launchers) this tab offers for a game, in the order given: by their `id` in the manifest, or by their position in the game's `launchers` (1 = the first). A game without an entry offers all of its options. |

- The list order is the tab order.
- A game can appear in **several** categories.
- With `launchOptions`, one package can be a different thing in each tab: the game itself in one, its challenges or a demo mode in another. A game that is left with a single option starts straight away when the player presses **A**, without the row of options; the leaderboard shown next to the game is the first one among the options on offer. Numbers the game doesn't have are skipped with a warning, and a game left with none isn't shown in that tab. Reordering a game's `launchers` changes what the numbers mean, not what the ids mean. In a signed-in player's Favourites tab a game offers what its categories offer between them. Launching over MQTT is not affected.
- An id that doesn't match an installed package is skipped with a warning in the log. Two categories resolving to the same `id` keep the first one.
- An installed game that isn't listed in any category is hidden from the carousel and the idle slideshow (the log says so at startup) but can still be launched over MQTT.
- With **no categories at all** (`categories: []` or the key omitted), every installed game is shown under a single "All games" tab, sorted by title - handy while setting up.
- With [remote management](#remote) enabled and a deployment applied, the deployment's categories are used instead of this section.

---

## Games

Each game is a self-contained folder in `games/` next to `config.yaml`:

```
~/.local/share/bar.side-quest.launcher/
├── config.yaml
├── help.md
└── games/
    ├── celeste/
    │   ├── manifest.yaml     ← title, developer, players, launch options, …
    │   ├── cover.jpg
    │   ├── background.jpg
    │   ├── logo.png
    │   ├── help.md
    │   ├── screenshots/1.jpg …
    │   └── launch/1.jpg …
    └── thps4/
        └── …
```

The folder name is the game id. Images are picked up automatically by file name - there are no URL fields to fill in. The complete specification (every manifest field, image sizes, launch options, controller layouts, zip rules) is in **[game-packages.md](game-packages.md)**; launcher types are detailed in [game-launchers.md](game-launchers.md).

The launcher watches the games folder: a package added, edited or removed shows up a moment later, without a restart (its artwork too). A game being played is never disturbed. Categories in this file are read at startup only. A broken package is skipped (the reason is logged) without affecting the others.

Useful commands (`side-launcher-cli` is the package CLI - a single binary from the [releases page](https://github.com/SideQuestBar/launcher/releases), or `bun run cli` from the repository; see [cli/README.md](../cli/README.md)):

| Command | Purpose |
|---|---|
| `side-launcher-cli check <zip\|folder>…` | Validate packages (or a whole `games/` folder) without installing |
| `side-launcher-cli install <zip\|folder> [--category <name>]` | Validate and install a package into the games folder, optionally listing it in a category here |
| `side-launcher-cli steam <app id>` | Scaffold a package for a Steam game from its store data (library cover, background, logo, screenshots) and optionally add it to a category |
| `side-launcher-cli new` | Scaffold a package by answering a few questions |

---

## Customising the help page

The in-app Help page renders `~/.local/share/bar.side-quest.launcher/help.md` as Markdown. The launcher writes a default `help.md` on first run if the file does not exist. Edit it freely to show your own instructions to users - control reminders, house rules, contact info, etc.

This general page is shown from the main menu (**Y** / Settings → Help) and, in the in-game menu, for games that ship neither a `help.md` nor a `controllerLayout` of their own (see [game-packages.md](game-packages.md#helpmd)).

### Translated help pages

If `ui.language` is not `en`, the launcher first looks for `help-<language>.md` next to `help.md` - `help-de.md` for German, `help-fr.md` for French - and falls back to `help.md` when that file doesn't exist. Only ASCII two-letter codes are honoured (so `help-de.md` works, `help-DE.md` and `help-de_AT.md` don't).

---

## Localisation (i18n)

The launcher ships with English (`en`), German (`de`), and French (`fr`) translations. The language is set once, in the config - there is deliberately no language picker on the cabinet, because the game content (titles, descriptions, help pages) is written in a single language and the launcher's own text should match it:

```yaml
ui:
  language: de
```

Unknown codes fall back to English.

### Adding a new language (for contributors)

1. Copy `src/i18n/locales/en.json` to `src/i18n/locales/<code>.json` and translate all values, keeping every `{{ placeholder }}`.
2. Copy `src/i18n/countries-en.ts` to `src/i18n/countries-<code>.ts` and translate the names (`new Intl.DisplayNames([code], { type: 'region' }).of('HU')` gives them to you).
3. Import both in `src/i18n/index.ts`, add the locale to the `dicts` object, and extend the `Locale` type.
4. Run `bun run i18n:check` to assert key and placeholder parity, and document the new code under `ui.language`.
