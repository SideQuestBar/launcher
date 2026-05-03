# Getting Started

This guide walks you from a clean Linux machine to a working SideLauncher cabinet: install the binary, write a first config, add games for every supported launcher type, hook the cabinet up to MQTT / Home Assistant, and keep it updated.

If you only want the short version, the [README](../README.md) covers it in one screen. This document is for the case where you are setting up a fresh station and want every step in order.

> **Most of this is automated:** `sudo ./scripts/setup-machine.sh <user>` checks the machine, installs the launcher, its dependencies and the emulators, configures KDE Plasma for kiosk use and writes `config.yaml` - see [machine-setup.md](machine-setup.md). The sections below are the manual equivalent, and the reference for what comes after the script (games, Steam settings, MQTT).

> Anywhere you see `<FILL_ME_IN>` the value depends on your specific machine or installation - replace it with what works on your setup.

---

## 1. Prerequisites

### Hardware / OS

- **OS:** Linux, x86_64. Other architectures and Windows / macOS are not supported.
- **Desktop:** KDE Plasma 6 (Wayland, recommended) or an X11 session. Other Wayland compositors are not supported ([window-management.md](window-management.md)).
- **Audio:** PulseAudio, or PipeWire with the PulseAudio compatibility layer.
- **Input:** Any gilrs-compatible gamepad (Xbox / DualShock / DualSense / generic XInput pads all work). A keyboard is enough for testing.

### Runtime packages

Install the WebKit and audio libraries the launcher needs at runtime:

**Arch / CachyOS / Manjaro**

```bash
sudo pacman -S webkit2gtk-4.1 libpulse
```

**Ubuntu / Debian**

```bash
sudo apt install libwebkit2gtk-4.1-0 libpulse0
```

**Fedora**

```bash
sudo dnf install webkit2gtk4.1 pulseaudio-libs
```

### Optional runtime packages

Only install what you need:

| Package | Needed for |
|---|---|
| `steam` | Steam games and Proton |
| `pcsx2` (or `pcsx2-qt`) | PlayStation 2 games |
| `duckstation-qt` | PlayStation 1 games |
| `systemd` | The Settings → Restart / Shutdown buttons |
| `xpadneo-dkms` | Xbox controller Guide button (USB + Bluetooth) |
| `qdbus6` (`qt6-tools` / `qdbus-qt6` / `qt6-qttools` / `qt6-tools-qdbus`) | In-game menu focus on KDE Plasma |
| `xdotool`, `wmctrl` | In-game menu focus on X11, and for XWayland windows on KDE Plasma |

> **KDE Plasma:** also set Focus Stealing Prevention to **None** or **Low** under *System Settings → Window Management → Window Behavior → Advanced*. Without this, the in-game menu will not raise the launcher window over the running game. See [window-management.md](window-management.md) for details.

---

## 2. Install the launcher

### Option A - Pre-built AppImage (recommended)

1. Open the [releases page](https://github.com/SideQuestBar/launcher/releases) and download the latest `SideLauncher_<version>_amd64.AppImage`.
2. Make it executable:
   ```bash
   chmod +x SideLauncher_<version>_amd64.AppImage
   ```
3. Move it somewhere on your `$PATH`. A common choice on a cabinet:
   ```bash
   mkdir -p ~/.local/bin
   mv SideLauncher_*_amd64.AppImage ~/.local/bin/sidequest-launcher.AppImage
   ```
4. Run it once to make sure WebKit / audio work:
   ```bash
   ~/.local/bin/sidequest-launcher.AppImage
   ```
   You should see an empty carousel; that's expected. To quit, close the window from your desktop environment (e.g. Alt+F4) or kill the process - there is no quit button in the kiosk UI (Escape opens the help window).

### Option B - Build from source

If you want to track `master` or contribute changes, follow [development.md](development.md). The short version:

```bash
git clone https://github.com/SideQuestBar/launcher.git
cd launcher
bun install
bun run tauri:build
```

The release binary lands at `src-tauri/target/release/sidequest-launcher`.

---

## 3. First-run configuration

On first launch the launcher creates its app data directory and drops in a default `help.md`. The directory is the standard XDG location for the app's identifier:

```
~/.local/share/bar.side-quest.launcher/
├── config.yaml          ← you create this
├── help.md              ← created on first run
├── help-de.md           ← optional, used when ui.language is de
├── playtime.json        ← created automatically on first launch
└── games/
    └── <game-id>/       ← one package per game: manifest.yaml + images
```

> In **development builds** (`bun run tauri dev`) the launcher first checks `./config.yaml` in the working directory, then falls back to the path above - and reads games from the `games/` folder next to whichever config it picked (`./games/` in that case). That makes it easy to iterate without touching the production install.

Copy the bundled example and edit it:

```bash
mkdir -p ~/.local/share/bar.side-quest.launcher
cp /path/to/launcher/config.yaml.example \
   ~/.local/share/bar.side-quest.launcher/config.yaml
```

The example file is annotated and covers every option. The full reference (every field, every default) is [docs/configuration.md](configuration.md); below we only walk through the bits you usually want to touch on a new cabinet.

### Minimum viable config

Every section of `config.yaml` is optional. Games are **not** listed in it - each game is a folder under `games/` (see [section 4](#4-adding-games)). The config only decides which tabs exist and which games go in them:

```yaml
ui:
  language: en              # en, de or fr - there's no language picker on the cabinet

categories:
  - label: Indie
    games: [celeste]
```

With no `categories` at all, every installed game is shown under a single "All games" tab - fine for a first test.

### Common UI tweaks

```yaml
ui:
  uiScale: 1.0                 # bump if your screen is small / large
  showClock: true              # bottom-right clock
  timeFormat: "24h"            # or "12h"
  launchDelaySecs: 5           # countdown before games launch (0 = instant)
  enablePlaytimeTracking: true # show total playtime in the info panel
  allowVolumeControl: true
  notch:
    text: "My Arcade"          # optional branding pill at the top of the screen
  idleMode:
    idleTimeoutSecs: 120       # 0 disables idle handling entirely
    slideDurationSecs: 30
    bottomLabel: "Press any button to play"
    autoCloseCountdownSecs: 120
    postLaunchGraceSecs: 300
```

### Autostart on login

To have the launcher come up automatically when the user logs in:

```yaml
autostart:
  enabled: true
  args: ["--log-level=info"]   # optional
```

The launcher reconciles `~/.config/autostart/*.desktop` on every boot, so flipping `enabled` - or editing `args` - and restarting once is enough. Changed args are written back into the entry's `Exec=` line; no manual cleanup needed.

---

## 4. Adding games

Each game is a **package**: a folder in `~/.local/share/bar.side-quest.launcher/games/` named after the game's id, containing a `manifest.yaml` and conventionally named images. The complete format - every field, image sizes, multiple launch options, controller layouts, zip rules - is in **[game-packages.md](game-packages.md)**; that's also the document to hand to developers who send you their games.

```
games/celeste/
├── manifest.yaml
├── cover.jpg            square, ≥600×600 - carousel tile
├── background.jpg       1920×1080
├── logo.png             optional, transparent
├── help.md              optional - rules / controls shown in the in-game Help
└── screenshots/
    ├── 1.jpg
    └── 2.jpg
```

After adding a package, list its id in a category and restart the launcher:

```yaml
categories:
  - label: Indie
    games: [celeste]
```

Three ways to get a package in place:

All three use **side-launcher-cli**, the package CLI (a single binary from the [releases page](https://github.com/SideQuestBar/launcher/releases), or `bun run cli` in the repository - see [cli/README.md](../cli/README.md)):

- **A developer sent you a zip** → `side-launcher-cli install their-game.zip` validates it and installs it (`side-launcher-cli check` only validates). Add `--category <name>` to list it in `config.yaml` at the same time.
- **A Steam game** → `side-launcher-cli steam <app id or store URL>` pulls the metadata, library cover, background, logo and screenshots from the Steam store, writes the package for you. Add it to a category in `config.yaml` afterwards (or `install --category`).
- **An itch.io game** → `side-launcher-cli itch <page URL>` does the same from the game's itch.io page (metadata, cover, screenshots). itch.io builds cannot be fetched by tools, so download the build from the page into the package and point the launch option at it.
- **By hand** → `side-launcher-cli new` asks for the details and writes the manifest, or create the folder yourself as in the examples below. Check it with `side-launcher-cli check ~/.local/share/bar.side-quest.launcher/games`.

Every manifest needs `title`, `developer`, `players`, `releaseDate` and at least one entry under `launchers`. The entry's `type` - `steam`, `executable`, `proton`, `pcsx2` or `duckstation` - decides how the game is started; [game-launchers.md](game-launchers.md) covers each in depth.

### 4a. Steam games

Find the app ID in the Steam store URL - for example `store.steampowered.com/app/504230/Celeste/` → `504230`.

`games/celeste/manifest.yaml`:

```yaml
title: Celeste
developer: "Maddy Makes Games"
players: 1
country: CA
releaseDate: 2018
tags: [Platformer, Indie]
description: |
  A tight precision platformer about climbing a mountain.
launchers:
  - type: steam
    appId: 504230
```

The launcher fires `xdg-open steam://rungameid/<appId>` and then watches `/proc` and Steam's own `appmanifest_<appId>.acf` to know when the game has started and stopped. You do **not** have to keep Steam running - discovery has no deadline, so a Steam cold-start (or a pre-launch update) is covered. See [game-launchers.md](game-launchers.md) for the details.

### 4b. Native Linux executables

Anything that's just a binary on disk. Relative paths point inside the package, so a developer can ship the whole game in the folder:

```yaml
launchers:
  - type: executable
    path: build/TowerFall          # = games/towerfall/build/TowerFall
    args: ["--fullscreen"]
```

Paths are always relative to the package: absolute paths, `~` and `..` are refused, so a package can't point at files elsewhere on the cabinet. A bare command name (`retroarch`) that the package doesn't ship is looked up on `$PATH`. Packaged binaries run with their own folder as the working directory (override with `workingDir`).

### 4c. Windows games via Proton

```yaml
launchers:
  - type: proton
    exe: bin/MyGame.exe                    # = games/<id>/bin/MyGame.exe
    # prefix: /custom/path                 # optional, defaults to <prefixRoot>/<exe-name>
    # extraEnv:
    #   DXVK_HUD: "fps"
    #   MANGOHUD: "1"
    # extraArgs: []
```

You can change which Proton install is used and where prefixes live under `runners.proton` in `config.yaml`:

```yaml
runners:
  proton:
    steamRoot: ~/.steam/root
    version: "Proton - Experimental"   # directory name under steamapps/common/
    prefixRoot: ~/.proton
```

Each game gets its own Wine prefix under `prefixRoot/<exe-name>/` on first launch.

### 4d. PlayStation 2 games (PCSX2)

```yaml
launchers:
  - type: pcsx2
    isoPath: thps4.iso                   # = games/<id>/thps4.iso
    # extraArgs:        # uncomment to override the global defaults
    #   - "-bigpicture"
    #   - "-fullscreen"
```

Global PCSX2 configuration lives under `runners.pcsx2` in `config.yaml`:

```yaml
runners:
  pcsx2:
    appImage: ~/.local/bin/PCSX2.AppImage   # or just `pcsx2-qt` if on PATH
    defaultArgs:
      - "-bigpicture"
      - "-fullscreen"
```

> ⚠️ `extraArgs` on a launch option **replaces** `defaultArgs` entirely - it does not merge. If you want to extend the defaults for one game, duplicate them in its `extraArgs`.

### 4e. PlayStation 1 games (DuckStation)

```yaml
launchers:
  - type: duckstation
    isoPath: crash-bandicoot.bin          # = games/<id>/crash-bandicoot.bin
    # extraArgs:        # uncomment to override the global defaults
    #   - "-batch"
    #   - "-fullscreen"
```

Same shape as PCSX2. Global defaults live under `runners.duckstation`:

```yaml
runners:
  duckstation:
    appImage: ~/.local/bin/DuckStation.AppImage   # or `duckstation-qt` if on PATH
    defaultArgs:
      - "-batch"        # exit DuckStation when the game powers off so the launcher regains focus
      - "-fullscreen"
```

### 4f. Several ways to start one game

A manifest can list several launch options - e.g. a story and a versus mode, or a game in two emulator configurations. The player then picks one from a row of tiles (pictures from `launch/1.jpg`, `launch/2.jpg`, …) after pressing **A**:

```yaml
launchers:
  - label: Story mode
    description: The full single-player campaign.
    type: executable
    path: build/Game.x86_64
  - label: Versus
    description: 2-4 players, last one standing wins.
    type: executable
    path: build/Game.x86_64
    args: ["--versus"]
```

A game with a single launch option starts directly.

### 4g. Images, help and controls

Images are discovered by name - `cover.jpg`, `background.jpg`, `logo.png`, `screenshots/<n>.jpg`, `launch/<n>.jpg` - no URLs in the manifest. A package without `cover.jpg` shows a built-in placeholder tile. An optional `help.md` and a `controllerLayout` block in the manifest feed the in-game **Help** page. Sizes and rules: [game-packages.md](game-packages.md#images).

Launcher-wide branding (the notch logo) lives at the app data root and is referenced as `app-asset://logo.png`.

---

## 5. Setting up Steam so it doesn't interfere

Steam is happy to take focus, start in Big Picture, and pop notifications at the worst moments. On a cabinet you want the launcher to be in charge. The settings below are the ones that tend to matter - adjust to taste:

- **Do not auto-start Steam at login.** Let the launcher start Steam on demand via `xdg-open steam://rungameid/<id>`. *Steam → Settings → Interface →* uncheck *"Run Steam when my computer starts"*.
- **Do not start in Big Picture mode** on cabinets where the launcher itself is the UI. *Steam → Settings → Interface →* set the start mode to the standard library, **not** Big Picture. (If you specifically want Big Picture to handle the in-game UI, leave it.)
- **Disable Steam notifications and announcements** so they don't pop over a running game. *Steam → Settings → Notifications →* turn off in-game / desktop notifications you don't want.
- **Skip the Steam Cloud sync dialog on quit** so games can exit cleanly without leaving a modal up. *Steam → Settings → Cloud →* enable cloud sync, then under each game's properties make sure the "show confirmation" dialog is off.
- **Steam overlay:** SideLauncher uses `SIGSTOP`/`SIGCONT` to pause the running game when the in-game menu opens. The Steam overlay generally co-exists fine with this, but if you see input weirdness when resuming, try disabling the overlay per-game (*right-click the game → Properties → General → Enable the Steam Overlay*).
- **Sign Steam in once manually** before you hand the cabinet over. The launcher cannot complete the Steam login flow for you.
- **`<FILL_ME_IN>`** - anything site-specific (family library, parental controls, region, big-picture controller layout) goes here.

You don't need Steam to be running when the launcher boots; the launcher will cold-start Steam when the first Steam game is launched (discovery waits for as long as Steam needs).

---

## 6. Configuring PCSX2 (PlayStation 2)

The launcher only spawns the PCSX2 binary with your ISO path appended. PCSX2 itself manages BIOS, controller bindings, and per-game settings.

1. **Install PCSX2.** Use your distro's package (`pcsx2`) or download the AppImage from [pcsx2.net](https://pcsx2.net). Make sure the binary is either on your `$PATH` as `pcsx2-qt` or point `runners.pcsx2.appImage` at the AppImage.
2. **Run PCSX2 once standalone** before the launcher tries to use it. The first run lets you walk through PCSX2's setup wizard.
3. **Provide a PS2 BIOS.** PCSX2 will not run games without one. Drop your dumped BIOS into the directory PCSX2 expects (the setup wizard prompts you for it). `<FILL_ME_IN>` - exact path / dump source depends on your hardware; do not link to or distribute BIOS files.
4. **Pick a renderer that works on your GPU.** *Settings → Graphics → Renderer*. `<FILL_ME_IN>` - common picks are Vulkan on AMD/Intel and DirectX/OpenGL on weaker hardware.
5. **Map your controllers** under *Settings → Controllers*. Save the profile so it survives reboots.
6. **Set the launcher's PCSX2 defaults** in `config.yaml`:
   ```yaml
   runners:
     pcsx2:
       appImage: ~/.local/bin/PCSX2.AppImage
       defaultArgs:
         - "-bigpicture"
         - "-fullscreen"
   ```
   `-bigpicture` puts PCSX2 in its full-screen UI mode and `-fullscreen` skips the windowed step. If a specific game needs different flags, set `extraArgs` on that game (remember: it replaces the defaults).
7. **Smoke-test from the carousel.** Pick a PS2 game; the launcher will spawn `<appImage> <args> <isoPath>` and watch `/proc` for the process to exit.

---

## 7. Configuring DuckStation (PlayStation 1)

Almost identical to PCSX2.

1. **Install DuckStation.** Distro package or the [DuckStation AppImage](https://www.duckstation.org). Point `runners.duckstation.appImage` at it (or rely on `duckstation-qt` being on `$PATH`).
2. **Run it once standalone** so the setup wizard runs.
3. **Provide a PS1 BIOS.** Same caveat as PCSX2: required to run games, no distribution links. `<FILL_ME_IN>`.
4. **Map controllers and pick a renderer.** *Settings → Controllers* / *Settings → Display*.
5. **Set the launcher defaults:**
   ```yaml
   runners:
     duckstation:
       appImage: ~/.local/bin/DuckStation.AppImage
       defaultArgs:
         - "-batch"
         - "-fullscreen"
   ```
   `-batch` makes DuckStation quit when the game is powered off, so the launcher regains focus instead of DuckStation sitting on its own UI.
6. **Smoke-test** from the carousel.

The launcher accepts `.bin`, `.cue`, `.iso`, `.chd`, and `.img` - anything DuckStation itself accepts as a command-line argument.

---

## 8. MQTT and Home Assistant

MQTT is optional. Configure it by adding an `mqtt` section to `config.yaml`; remove the section to disable it.

### 8a. Stand up a broker

If you don't already have one, install Mosquitto on the same machine or on your home server:

```bash
# Arch
sudo pacman -S mosquitto
# Ubuntu / Debian
sudo apt install mosquitto mosquitto-clients
```

Then enable it (`<FILL_ME_IN>` - your broker setup depends on whether you want anonymous access, password auth, TLS, etc.).

### 8b. Point the launcher at your broker

```yaml
mqtt:
  host: "<FILL_ME_IN>"               # broker hostname or IP, e.g. 192.168.1.100
  port: 1883                          # optional, default 1883
  username: "<FILL_ME_IN>"           # optional
  password: "<FILL_ME_IN>"           # optional
  machine_id: "cab-01"                # optional, defaults to system hostname
  topic_prefix: "gamestation"         # optional, default "gamestation"
  qos: 1                              # optional, 0/1/2
  discovery: true                     # turn on Home Assistant auto-discovery
  discovery_prefix: "homeassistant"   # default; only used if discovery: true
  allow_system_actions: true          # opt-in (default false): accept restart/reboot/shutdown over MQTT
```

After restarting the launcher, watch the broker for traffic:

```bash
mosquitto_sub -h <FILL_ME_IN> -v -t 'gamestation/#'
```

You should see:

- `gamestation/<machine_id>/availability` = `online`
- `gamestation/<machine_id>/state` with the current state JSON (retained)
- Individual `state/<field>` leaves for naive subscribers

### 8c. Home Assistant - auto-discovery (easy mode)

With `discovery: true`, Home Assistant auto-creates a single device named `SideLauncher (<machine_id>)`. No YAML changes needed on the HA side. The device exposes:

- **Sensors** for `Launcher state`, `Current game`, `Only-game restriction`, `Last input`
- **Binary sensors** for `Slideshow active` and `In-game idle prompt`
- **Switch** `Lock UI`
- **Buttons** for `Close game`, `Easter egg`, `Start slideshow`, `Reset only-game`, `Unlock category`, and (only if `allow_system_actions: true`) `Restart launcher`, `Reboot system`, `Shutdown system`
- **Selects** for `Launch game`, `Only-game`, `Locked category`

All entities advertise the launcher's availability topic, so HA shows them as *Unavailable* whenever the launcher disconnects.

### 8d. Home Assistant - manual YAML (`discovery: false`)

If you'd rather wire the entities yourself, see the full template in [docs/mqtt.md](mqtt.md#option-2---manual-entities-discovery-false). The short version:

```yaml
mqtt:
  sensor:
    - name: "SideLauncher state"
      state_topic: "gamestation/cab-01/state"
      value_template: "{{ value_json.state }}"
      json_attributes_topic: "gamestation/cab-01/state"
      availability_topic: "gamestation/cab-01/availability"
  switch:
    - name: "SideLauncher lock"
      state_topic: "gamestation/cab-01/state"
      value_template: "{{ 'ON' if value_json.locked else 'OFF' }}"
      command_topic: "gamestation/cab-01/locked/set"
      availability_topic: "gamestation/cab-01/availability"
  button:
    - name: "SideLauncher close game"
      command_topic: "gamestation/cab-01/cmd/close_game"
      availability_topic: "gamestation/cab-01/availability"
```

### 8e. Useful commands

Every command can be sent to a dedicated per-command topic. Examples:

```bash
# Launch Celeste
mosquitto_pub -h <FILL_ME_IN> -t 'gamestation/cab-01/cmd/launch_game' -m 'celeste'

# Lock the UI (toggle)
mosquitto_pub -h <FILL_ME_IN> -t 'gamestation/cab-01/cmd/lock' -m ''

# Stop the running game
mosquitto_pub -h <FILL_ME_IN> -t 'gamestation/cab-01/cmd/close_game' -m ''

# Restrict the launcher to a single game
mosquitto_pub -h <FILL_ME_IN> -t 'gamestation/cab-01/cmd/only_game' -m 'celeste'
```

Every command produces an acknowledgement on `gamestation/<machine_id>/cmd_result` with `{action, ok, message}`. The full list of commands and the full state machine live in [docs/mqtt.md](mqtt.md).

---

## 9. Keeping the launcher up to date

The launcher can self-update from GitHub releases. It's **off by default** because cabinets generally don't want a binary swap mid-event.

```yaml
updater:
  enabled: true              # check for updates on every boot
  channel: stable            # "stable" follows v*.*.* releases
                             # "prerelease" follows the rolling pre-release tag
  checkDelaySecs: 30         # wait this long after boot before checking
```

- **`stable`** pulls from the latest tagged `v*.*.*` release.
- **`prerelease`** follows the rolling `rolling-prerelease` tag that master CI updates on every push. Expect rougher edges.

The updater runs in both dev and release builds - the only gate is the `updater.enabled` flag, so with the default `enabled: false` it never touches the network.

If you'd rather update manually, just replace the AppImage:

```bash
mv ~/.local/bin/sidequest-launcher.AppImage ~/.local/bin/sidequest-launcher.AppImage.bak
mv ~/Downloads/SideLauncher_<new>_amd64.AppImage ~/.local/bin/sidequest-launcher.AppImage
chmod +x ~/.local/bin/sidequest-launcher.AppImage
```

The autostart entry, `config.yaml`, `playtime.json`, and per-game assets all live outside the AppImage so they survive upgrades.

### Updating PCSX2 / DuckStation

The launcher does not manage emulator versions. Update PCSX2 and DuckStation through their own AppImages or your distro's package manager, then re-test one game per emulator. If you renamed the AppImage file, update `runners.pcsx2.appImage` / `runners.duckstation.appImage` accordingly.

### Updating Steam / Proton

Steam updates itself. To pin a Proton version, set `runners.proton.version` to the directory name under `~/.steam/root/steamapps/common/` (for example `"Proton - Experimental"` or `"Proton 9.0"`).

---

## 10. Where to go next

| Want to… | Read |
|---|---|
| See every config field with defaults | [configuration.md](configuration.md) |
| Package a game / brief a game developer | [game-packages.md](game-packages.md) |
| Understand each launcher type in depth | [game-launchers.md](game-launchers.md) |
| Wire deeper MQTT automations | [mqtt.md](mqtt.md) |
| Debug compositor focus problems | [window-management.md](window-management.md) |
| Build from source / contribute | [development.md](development.md) |
| Cut a release | [releasing.md](releasing.md) |

If something doesn't work, the per-launch log under `~/.local/share/bar.side-quest.launcher/sidequest-launcher-<timestamp>.log` is usually the first place to look. Set `logging.level: debug` in `config.yaml` (or pass `--log-level=debug` on the command line) to crank up verbosity.
