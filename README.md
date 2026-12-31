# SideLauncher

A customisable, controller-friendly game launcher for PC + wide screen couch setups. Launches Steam, standalone Linux and Windows (via Proton), PS2 (via PCSX2) and PS1 (via DuckStation) games. 

The project is made for [SideQuest Bar](https://side-quest.bar) in Budapest. We showcase indie games on our game stations (Linux PCs) with this launcher.

Built with [Tauri](https://tauri.app), [SolidJS](https://solidjs.com), and Rust.

![License: GPL-3.0-or-later](https://img.shields.io/badge/License-GPL--3.0--or--later-blue.svg)

---

## Features

- **Game carousel** - browse by category with cover art, screenshots, description, and metadata. It also includes a screenshot viewer. A game can sit in several categories.
- **Drop-in game packages** - each game is a folder (`games/<id>/`) with a `manifest.yaml` and conventionally named images; developers can send a zip that is validated and installed with one command. The launcher watches its games folder, so a package added, updated or removed shows up without a restart. See [docs/game-packages.md](docs/game-packages.md).
- **Multi-source launcher** - Steam, standalone executables, Proton (Windows), PCSX2 (PS2), DuckStation (PS1).
- **Multiple launch options** - a game can offer several ways to start (modes, builds, emulator setups), picked from a scrollable row of tiles.
- **In-game menu** - Pauses the game (if supported) and opens on how to play it: the controller layout, where the PlayStation buttons are on an Xbox controller (PS1 / PS2 games), and the game's rules. Next to it: what was started, who is playing and for how long, the leaderboard, settings and the way out.
- **Idle mode** - When not interacted with for a while, an idle action will trigger a random slideshow of available games or notify the user that the game will auto-close unless interrupted.
- **Easily customisable** - Many options allow to change the UI (scaling, menus, ...), controller deadzone and vibration, idle mode, game attributes and more.
- **MQTT integration** - You can allow the launcher to publish states and receives commands from an MQTT server, allowing you to monitor and control the launcher and machine. It is also possible to set up auto-discovery for Home Assistant.
- **Per-game playtime tracking** - Displays total and session playtime for games. 
- **Lock/Launch/Close actions** - Via MQTT, it's possible to lock the launcher, launch a game or close it.
- **Single-game (`only_game`) or Single-category (`lock_category`) mode** - Ideal for showcases, you can lock the launcher down to display a single game or only one category via an MQTT action.
- **Multi-language UI** - English, German, or French, chosen once in the config (`ui.language`) to match your game content, with an optional `help-<language>.md` falling back to `help.md`.
- **Autostart on login** - optional XDG autostart entry managed from the config (`autostart.enabled`), for boot-to-launcher kiosk setups.
- **Auto-updates (opt-in)** - Launcher can self-update from a GitHub release on the configured channel (`stable` or `prerelease`). Off by default; see [docs/configuration.md](docs/configuration.md#auto-updates)
- **System updates (opt-in)** - The launcher counts the operating system's pending updates (CachyOS / Arch, Fedora, Debian / Ubuntu) and installs them on demand or in a nightly window, never during a game. Off by default; see [docs/system-updates.md](docs/system-updates.md)
- **Remote management (SideQuest only)** - SideQuest cabinets can be managed from the SideQuest Launcher Web platform. The platform is not open source, so the feature is not documented here; it is off by default and the launcher works fully standalone.

---

## Download

> Pre-release builds are produced for every commit to `master`; tagged releases are produced when a version tag is pushed. Download the latest from the [Releases page](https://github.com/SideQuestBar/launcher/releases).

See [Building from Source](#building-from-source) below.

---

## System Requirements

> **Setting up a cabinet?** `sudo ./scripts/setup-machine.sh <user>` checks the machine, installs everything below (plus Steam, PCSX2 and DuckStation if you want them), configures KDE Plasma for kiosk use and writes `config.yaml`. See [docs/machine-setup.md](docs/machine-setup.md).

- **OS**: Linux (x86_64) with **glibc 2.44 or newer** (`ldd --version`): an up-to-date CachyOS or Arch is what it is built on and for. Debian and Ubuntu are not supported
- **Desktop**: KDE Plasma 6 (Wayland, recommended) or an X11 session. Other Wayland compositors are not supported - see [docs/window-management.md](docs/window-management.md)
- **Audio**: PulseAudio or PipeWire (with PulseAudio compatibility layer)

> Linux is the chosen target platform. SideLauncher relies on PulseAudio/PipeWire for volume control, systemd for shutdown/restart, `/proc` for process tracking, and KWin (KDE Plasma) or X11 for in-game window focus. Windows support may come later.

### Runtime dependencies

**Arch / CachyOS / Manjaro:**
```bash
sudo pacman -S webkit2gtk-4.1 libpulse
```

**Fedora:**
```bash
sudo dnf install webkit2gtk4.1 pulseaudio-libs
```

### Optional runtime dependencies

| Dependency | Required for |
|---|---|
| `steam` | Launching Steam games |
| `proton` (via Steam) | Windows games via Proton |
| `pcsx2` / `pcsx2-qt` | PlayStation 2 emulation |
| `duckstation-qt` | PlayStation 1 emulation |
| `systemd` | Restart / Shutdown controls |
| `xpadneo-dkms` | Guide button on Xbox controllers (Bluetooth/USB) |
| `qdbus6` (`qt6-tools` / `qdbus-qt6` / `qt6-qttools` / `qt6-tools-qdbus`) | In-game menu window focus on KDE Plasma |
| `xdotool`, `wmctrl` | In-game menu window focus on X11, and for XWayland windows on KDE Plasma |

> **KDE Plasma (Wayland):** Set Focus Stealing Prevention to **None** or **Low** in System Settings → Window Management → Window Behavior → Advanced (`scripts/setup-machine.sh` does this). See [docs/window-management.md](docs/window-management.md).

---

## Building from Source

### Prerequisites

1. **Rust** (stable) - [rustup.rs](https://rustup.rs)
2. **Bun** - [bun.com](https://bun.com)
3. System libraries with dev headers (see [docs/development.md](docs/development.md))

The Tauri CLI is installed automatically as the `@tauri-apps/cli` devDependency by `bun install` - no separate `cargo install tauri-cli` needed.

### Steps

```bash
git clone https://github.com/SideQuestBar/launcher.git
cd launcher
bun install
bun run tauri dev       # development build (windowed, hot-reload)
bun run tauri:build     # production build (full-screen, optimised)
```

The production binary will be at `src-tauri/target/release/sidequest-launcher`.

---

## Configuration

**Production** builds read configuration from:

```
~/.local/share/bar.side-quest.launcher/config.yaml
```

**Development** builds (`bun run tauri dev`) check `./config.yaml` in the project root first, then fall back to the same production path above.

Pass `--config <PATH>` to load another file instead; game packages are then read from `games/` next to it.

To set up your config:

```bash
# Production
cp config.yaml.example ~/.local/share/bar.side-quest.launcher/config.yaml

# Dev (shortcut - keeps your production config untouched)
cp config.yaml.example ./config.yaml
```

`config.yaml` holds the launcher-wide settings and the categories. Games live next to it, one package folder per game:

```
~/.local/share/bar.side-quest.launcher/
├── config.yaml
└── games/
    └── celeste/
        ├── manifest.yaml
        ├── cover.jpg
        ├── background.jpg
        └── screenshots/1.jpg …
```

Packages are created, validated and installed with **side-launcher-cli**, a standalone CLI
(Linux and Windows binaries on the [releases page](https://github.com/SideQuestBar/launcher/releases),
or `bun run cli` from this repository - see [cli/README.md](cli/README.md)):

```bash
side-launcher-cli install some-game.zip   # validate + install a package from a developer
side-launcher-cli check <zip|folder>      # validate only
side-launcher-cli steam 504230            # scaffold a package from a Steam store page
side-launcher-cli itch https://studio.itch.io/game   # scaffold a package from an itch.io page
side-launcher-cli new                     # scaffold a package by hand
```

See [docs/configuration.md](docs/configuration.md) for the full config reference (categories, UI, runners, MQTT, …) and [docs/game-packages.md](docs/game-packages.md) for the package format - the document to hand to game developers.

---

## Controls

> Button labels below follow Xbox layout. On PlayStation pads, △ = Y, □ = X, ○ = B, ✕ = A.

| Input | Action |
|---|---|
| Left / Right arrow or D-pad | Browse games |
| Up / Down arrow or D-pad | Scroll the description. Down past the end opens the launch options of games that have several |
| LB / RB or Tab | Switch category |
| A or Enter | Launch the selected game - or, if it has several launch options, open them (Left/Right to pick, A to start, B or Up to close) |
| X or Space | Open the screenshot viewer |
| Y or Escape | Open the help window (shortcut - also available from the menu) |
| Start | Open the menu (settings, help, about, restart, shutdown) |
| B | Back / close |
| View or P | Player sign-in panel (QR code) / sign out - only with player sign-in enabled (SideQuest platform) |
| RT or F | Add / remove the selected game from the signed-in player's favourites |
| Right stick press or L | Show the leaderboard's next period (today, this month, …) - they also take turns by themselves |
| Share or Print Screen | Screenshot of the running game, saved to the signed-in player's profile |
| Guide | Open the in-game menu while a game is running. On a controller without a Guide button, Start does it (otherwise Start belongs to the game). Inside the menu: D-pad up/down to highlight an entry (Resume, Restart for launch options that allow it, Settings, Close Game), A to select, LB / RB (or left/right) to switch between Controls & help, Leaderboard and About game, right stick up/down (Page Up / Page Down) to scroll, B / Guide to return to the game. |

---

## MQTT Remote Control

When MQTT is configured, the launcher publishes retained state, advertises availability via Last Will & Testament, and listens for remote commands. Field names use `snake_case`. Topics are namespaced under `<topic_prefix>/<machine_id>/…` (default prefix: `gamestation`).

**Availability:** `gamestation/<machine_id>/availability` - `online` / `offline` (LWT-driven)

**State topic:** `gamestation/<machine_id>/state` (retained JSON)

```json
{
  "state": "idle | menu | pre-launching | launching | playing | overlay | exiting",
  "game": "game-id or null",
  "last_input": "2026-05-03T14:30:45.123Z",
  "last_launch": "game-id or null",
  "locked": false,
  "locked_category": "category-id or null",
  "only_game": "game-id or null",
  "slideshow": false,
  "in_game_idle_prompt_active": false
}
```

`slideshow` is true while the idle game slideshow is on screen (implies `state == "idle"`). `in_game_idle_prompt_active` is true while the in-game "Still there?" auto-close prompt is shown over a paused game (implies `state == "overlay"`). `last_launch` holds the game id of the most recent MQTT-requested launch - it is set briefly while the launch is dispatched and then cleared. Each field is also published individually under `state/<field>` for naive subscribers.

**Commands:**

| Per-command topic (recommended) | Payload | Description |
|---|---|---|
| `gamestation/<machine_id>/cmd/lock` | (ignored) | Toggle UI lock (alias: `lock_toggle`) |
| `gamestation/<machine_id>/locked/set` | `ON` / `OFF` | Set UI lock to a specific state (HA switch) |
| `gamestation/<machine_id>/cmd/lock_category` | `<category_id>` | Lock the user to a single category |
| `gamestation/<machine_id>/cmd/unlock_category` | (ignored) | Clear the per-category lock |
| `gamestation/<machine_id>/cmd/launch_game` | `<game_id>` or `{"gameId":"…","launchOption":2}` | Launch a specific game (optionally a specific launch option, 1-based) |
| `gamestation/<machine_id>/cmd/close_game` | (ignored) | Stop the running game |
| `gamestation/<machine_id>/cmd/only_game` | `<game_id>` or empty | Restrict launcher to one game (toggle) |
| `gamestation/<machine_id>/cmd/clear_only_game` | (ignored) | Lift an `only_game` restriction |
| `gamestation/<machine_id>/cmd/slideshow` | (ignored) | Start the idle slideshow now (alias: `start_slideshow`); there is no force-off - any input on the cabinet dismisses it |
| `gamestation/<machine_id>/cmd/easter_egg` | (ignored) | Trigger the easter-egg overlay |
| `gamestation/<machine_id>/cmd/sync` | (ignored) | Run a SideQuest remote-management sync now (acks `remote disabled` when it is off) |
| `gamestation/<machine_id>/cmd/upload_logs` | (ignored) | Send the launcher's log files to the SideQuest web platform (acks `remote disabled` when remote management is off) |
| `gamestation/<machine_id>/cmd/check_updates` | (ignored) | Look for updates of the operating system now |
| `gamestation/<machine_id>/cmd/system_update` | (ignored) | Install the operating system's pending updates; restarts the machine once no game is running |
| `gamestation/<machine_id>/cmd/check_launcher_update` | (ignored) | Look for a new version of the launcher now |
| `gamestation/<machine_id>/cmd/launcher_update` | (ignored) | Download and install the newest version of the launcher; it runs after the next restart |
| `gamestation/<machine_id>/cmd/restart` | (ignored) | Restart the launcher process |
| `gamestation/<machine_id>/cmd/reboot` | (ignored) | Reboot the machine |
| `gamestation/<machine_id>/cmd/shutdown` | (ignored) | Power off the machine |

Every command produces an acknowledgement on `gamestation/<machine_id>/cmd_result`. Destructive system actions are gated by `mqtt.allow_system_actions` in the config (default: `false` - opt in deliberately). TLS is supported via `mqtt.tls` (see [docs/mqtt.md](docs/mqtt.md)).

**Home Assistant auto-discovery:** set `mqtt.discovery: true` in the config and the launcher will self-register a single device with sensors, binary sensors, a switch, buttons, and "Launch game" / "Only-game" / "Locked category" selects on connect - no HA YAML required.

See [docs/mqtt.md](docs/mqtt.md) for the full state machine, discovery topics, manual HA configuration example, and reconnect/backoff behaviour.

---

## Documentation

| Document | Contents |
|---|---|
| [docs/architecture.md](docs/architecture.md) | System overview, data flows, component roles |
| [docs/configuration.md](docs/configuration.md) | Full config reference |
| [docs/game-launchers.md](docs/game-launchers.md) | Launcher type details and process lifecycle |
| [docs/mqtt.md](docs/mqtt.md) | MQTT topics, state machine, and action reference |
| [docs/machine-setup.md](docs/machine-setup.md) | The setup script and the recommended cabinet machine |
| [docs/system-updates.md](docs/system-updates.md) | Keeping the cabinet's operating system up to date |
| [docs/emulators.md](docs/emulators.md) | Setting up PCSX2 and DuckStation on a cabinet |
| [docs/window-management.md](docs/window-management.md) | Window focus on KDE Plasma and X11 |
| [docs/development.md](docs/development.md) | Dev setup, code style, common tasks |
| [docs/releasing.md](docs/releasing.md) | Release process, pre-release vs. stable, auto-update keys |

---

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for the full guidelines and [SECURITY.md](SECURITY.md) for how to report vulnerabilities.

1. Fork the repository and create a branch from `master`.
2. Install dependencies: `bun install`
3. Run the dev build to confirm everything works: `bun run tauri dev`
4. Make your changes following the conventions in [docs/development.md](docs/development.md).
5. Open a pull request against `master`.

**Commit style:** This project uses [Conventional Commits](https://www.conventionalcommits.org/). Prefix every commit message with a type: `feat:`, `fix:`, `docs:`, `chore:`, `refactor:`, `perf:`, `test:`, or `style:`. Breaking changes must include a `!` after the type (e.g. `feat!:`) or a `BREAKING CHANGE:` footer.

**Bug reports:** Include your distro, desktop session (KDE Plasma Wayland / X11), the relevant `config.yaml` section, and any output from `~/.local/share/bar.side-quest.launcher/sidequest-launcher-<timestamp>.log` around the failure.

---

## License

SideLauncher is licensed under the [GNU General Public License v3.0 or later](LICENSE).

Copyright © 2026 Rafael Keramidas <raf@side-quest.bar>

---

## Development tooling

Portions of this codebase and its documentation were written with the assistance of [Claude Code](https://claude.ai/code).
