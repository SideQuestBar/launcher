# SideLauncher

A customisable, controller-friendly game launcher for arcade cabinets, living room setups, and kiosk environments. Browse your game library, watch trailers, and launch games — all without touching a keyboard or mouse.

Built with [Tauri](https://tauri.app), [SolidJS](https://solidjs.com), and Rust.

![License: GPLv3](https://img.shields.io/badge/License-GPLv3-blue.svg)

---

## Features

- **Game carousel** — browse by category with cover art, screenshots, description, and metadata
- **Mixed media viewer** — full-screen carousel of trailers and screenshots; YouTube links and local/HTTP video files (`.mp4`, `.webm`, `.mov`, `.ogg`) play side-by-side, auto-detected from the URL
- **Multi-source launcher** — Steam, standalone executables, Proton (Windows), PCSX2 (PS2), DuckStation (PS1)
- **Full controller support** — any gamepad via gilrs/XInput; keyboard also supported
- **Haptic feedback** — short rumble pulse on every navigation event, on pads with force-feedback support; toggleable in Settings and persisted across launches
- **Category tabs** — organise games into custom categories
- **Settings menu** — language selection, system volume control, and controller vibration toggle
- **System controls** — optional restart and shutdown buttons
- **MQTT integration** — publish launcher state and receive remote commands (lock, launch, shutdown…)
- **Customisable help page** — edit `help.md` in the config directory
- **Lock mode** — disable all user input remotely via MQTT
- **Consolidated in-game view** — a single full-screen "Playing" view drives the launching, playing, and exiting phases of a game session, including the in-game menu (Settings, Help, About game, optional Restart launcher, Exit game)
- **Per-game playtime tracking** — optional, persisted across sessions, shown in the info panel and inside the in-game menu
- **Idle screensaver** — optional, kiosk-style game slideshow that fades in after a configurable inactivity timeout, cycling through your library with a random screenshot, logo/title, metadata and a customisable bottom call-to-action label. Exiting the slideshow drops the user back on the carousel pointing at whichever game was on screen.
- **Auto-close on idle** — when a game has been left running with no controller activity, the launcher pops to the foreground with the same "Exit game" dialogue that the menu shows, plus an `Auto closing in XXX…` countdown before terminating the game
- **Single-game (`only_game`) mode** — when MQTT-restricted to a single game, the carousel and category strip are hidden, the slideshow is suppressed, and the bottom-bar navigation hint disappears
- **File logging** — every session writes to `~/.local/share/sidequest-launcher/sidequest-launcher.log` (configurable). Log level is set in `config.yaml`, via the `RUST_LOG` env var, or with the `--log-level <LEVEL>` CLI flag

---

## Download

> Pre-release builds are produced for every commit to `master`; tagged releases are produced when a version tag is pushed. Download the latest from the [Releases page](https://github.com/Side-Quest-Bar/launcher/releases).

See [Building from Source](#building-from-source) below.

---

## System Requirements

- **OS**: Linux (x86_64)
- **Display**: X11 or Wayland
- **Audio**: PulseAudio or PipeWire (with PulseAudio compatibility layer)

> Linux is the chosen target platform. SideLauncher relies on PulseAudio/PipeWire for volume control, systemd for shutdown/restart, `/proc` for process tracking, and Linux-specific window managers (Hyprland, Sway, KWin, X11) for in-game window focus. Windows support may come later.

### Runtime dependencies

**Arch / CachyOS / Manjaro:**
```bash
sudo pacman -S webkit2gtk-4.1 gst-plugins-base gst-plugins-good gst-plugins-bad gst-libav libpulse
```

**Ubuntu / Debian:**
```bash
sudo apt install libwebkit2gtk-4.1-0 gstreamer1.0-plugins-base gstreamer1.0-plugins-good \
  gstreamer1.0-plugins-bad gstreamer1.0-libav libpulse0
```

**Fedora:**
```bash
sudo dnf install webkit2gtk4.1 gstreamer1-plugins-base gstreamer1-plugins-good \
  gstreamer1-plugins-bad-free gstreamer1-plugin-libav pulseaudio-libs
```

> **GStreamer note:** Without `gst-plugins-good` video playback (trailers in the media viewer) will fail with `autoaudiosink not found`. The idle slideshow is image-only and does not need GStreamer.

### Optional runtime dependencies

| Dependency | Required for |
|---|---|
| `steam` | Launching Steam games |
| `proton` (via Steam) | Windows games via Proton |
| `pcsx2` / `pcsx2-qt` | PlayStation 2 emulation |
| `duckstation-qt` | PlayStation 1 emulation |
| `systemd` | Restart / Shutdown controls |
| `xpadneo-dkms` | Guide button on Xbox controllers (Bluetooth/USB) |
| `xdotool` | In-game menu window focus on X11 |
| `hyprctl` (with `hyprland`) | In-game menu window focus on Hyprland |
| `swaymsg` (with `sway`) | In-game menu window focus on Sway |
| `qdbus6` (with `qt6-tools`) | In-game menu window focus on KDE Plasma |

> **KDE Plasma (Wayland):** Set Focus Stealing Prevention to **None** or **Low** in System Settings → Window Management → Window Behavior → Advanced. See [docs/window-management.md](docs/window-management.md).

---

## Building from Source

### Prerequisites

1. **Rust** (stable) — [rustup.rs](https://rustup.rs)
2. **Bun** — [bun.sh](https://bun.sh)
3. **Tauri CLI** — `cargo install tauri-cli`
4. System libraries with dev headers (see [docs/development.md](docs/development.md))

### Steps

```bash
git clone https://github.com/Side-Quest-Bar/launcher.git
cd launcher
bun install
bunx tauri dev       # development build (windowed, hot-reload)
bunx tauri build     # production build (full-screen, optimised)
```

The production binary will be at `src-tauri/target/release/sidequest-launcher`.

---

## Configuration

The launcher reads its configuration from `~/.config/sidequest-launcher/config.yaml`.

```bash
cp config.yaml.example ~/.config/sidequest-launcher/config.yaml
```

See [docs/configuration.md](docs/configuration.md) for the full reference, including all game launcher types, emulator runner config, categories, labels, and asset paths.

---

## Controls

| Input | Action |
|---|---|
| Left / Right arrow or D-pad | Browse games |
| Up / Down arrow or D-pad | Scroll the description |
| LB / RB or Tab | Switch category |
| A or Enter | Launch selected game |
| X or Space | Open the trailer / screenshot viewer |
| Y or Escape | Open the help window (shortcut — also available from the menu) |
| Start | Open the menu (settings, help, about, restart, shutdown) |
| B | Back / close |
| Guide / Start | Open the in-game menu while a game is running. Inside the menu: D-pad up/down to highlight an item, A to select, B / Guide to return to the game. The menu offers Settings, Help (per-game if defined, otherwise general), About game, Restart launcher (if enabled), and Exit game. |

---

## MQTT Remote Control

When MQTT is configured, the launcher publishes retained state, advertises availability via Last Will & Testament, and listens for remote commands. Field names use `snake_case`. Topics are namespaced under `<topic_prefix>/<machine_id>/…` (default prefix: `gamestation`).

**Availability:** `gamestation/<machine_id>/availability` — `online` / `offline` (LWT-driven)

**State topic:** `gamestation/<machine_id>/state` (retained JSON)

```json
{
  "state": "idle | menu | pre-launching | launching | playing | overlay | exiting",
  "game": "game-id or null",
  "last_input": "2026-05-03T14:30:45.123Z",
  "locked": false,
  "only_game": "game-id or null",
  "slideshow": false,
  "in_game_idle_prompt_active": false
}
```

`slideshow` is true while the idle game slideshow is on screen (implies `state == "idle"`). `in_game_idle_prompt_active` is true while the in-game "Still there?" auto-close prompt is shown over a paused game (implies `state == "overlay"`). Each field is also published individually under `state/<field>` for naive subscribers.

**Commands:**

| Per-command topic (recommended) | Payload | Description |
|---|---|---|
| `gamestation/<machine_id>/cmd/lock` | (ignored) | Toggle UI lock |
| `gamestation/<machine_id>/locked/set` | `ON` / `OFF` | Set UI lock to a specific state (HA switch) |
| `gamestation/<machine_id>/cmd/launch_game` | `<game_id>` | Launch a specific game |
| `gamestation/<machine_id>/cmd/close_game` | (ignored) | Stop the running game |
| `gamestation/<machine_id>/cmd/only_game` | `<game_id>` or empty | Restrict launcher to one game (toggle) |
| `gamestation/<machine_id>/cmd/restart` | (ignored) | Restart the launcher process |
| `gamestation/<machine_id>/cmd/reboot` | (ignored) | Reboot the machine |
| `gamestation/<machine_id>/cmd/shutdown` | (ignored) | Power off the machine |

The legacy combined-action topic `gamestation/<machine_id>/action` (JSON `{"action":"…","gameId":"…"}`) is also still accepted. Every command produces an acknowledgement on `gamestation/<machine_id>/cmd_result`. Destructive system actions are gated by `mqtt.allow_system_actions` in the config (default: `true`).

**Home Assistant auto-discovery:** set `mqtt.discovery: true` in the config and the launcher will self-register a single device with sensors, binary sensors, a switch, buttons, and a "Launch game" select on connect — no HA YAML required.

See [docs/mqtt.md](docs/mqtt.md) for the full state machine, discovery topics, manual HA configuration example, and reconnect/backoff behaviour.

---

## Documentation

| Document | Contents |
|---|---|
| [docs/architecture.md](docs/architecture.md) | System overview, data flows, component roles |
| [docs/configuration.md](docs/configuration.md) | Full config reference |
| [docs/game-launchers.md](docs/game-launchers.md) | Launcher type details and process lifecycle |
| [docs/mqtt.md](docs/mqtt.md) | MQTT topics, state machine, and action reference |
| [docs/window-management.md](docs/window-management.md) | Multi-compositor focus handling |
| [docs/development.md](docs/development.md) | Dev setup, code style, common tasks |

---

## Contributing

1. Fork the repository and create a branch from `master`.
2. Install dependencies: `bun install`
3. Run the dev build to confirm everything works: `bun run tauri dev`
4. Make your changes following the conventions in [docs/development.md](docs/development.md).
5. Open a pull request against `master`.

**Commit style:** This project uses [Conventional Commits](https://www.conventionalcommits.org/). Prefix every commit message with a type: `feat:`, `fix:`, `docs:`, `chore:`, `refactor:`, `perf:`, `test:`, or `style:`. Breaking changes must include a `!` after the type (e.g. `feat!:`) or a `BREAKING CHANGE:` footer.

**Bug reports:** Include your distro, `gst-inspect-1.0 --version` output, the relevant config section, and any terminal errors.

---

## License

SideLauncher is licensed under the [GNU General Public License v3.0 or later](LICENSE).

Copyright © 2026 Rafael Keramidas <raf@side-quest.bar>

---

## Disclaimer

Portions of this codebase and its documentation were written with the assistance of [Claude Code](https://claude.ai/code).

