# Game Launcher Types

Each game entry in `config.yaml` requires a `launcher` block that specifies how the game is started. There are five launcher types.

---

## `steam`

Launches a Steam game by its app ID.

```yaml
launcher:
  type: steam
  appId: 504230
```

| Field | Type | Required | Description |
|---|---|---|---|
| `appId` | integer | yes | Steam application ID (visible in the store URL) |

### How it works

The launcher opens `steam://rungameid/<appId>` via `xdg-open`. Steam handles the actual launch. Because Steam does not give us a direct child process to monitor, the backend tracks the game using two independent signals, with a generous cold-start window:

1. **Cmdline scan**: poll `/proc` for any process whose `cmdline` contains `AppId=<appId>\0` (NUL-terminated to avoid prefix collisions like `AppId=4801` matching `AppId=480`). Catches the Steam reaper, `pressure-vessel-wrap`, and any other Steam helper that argv-stamps the app id.
2. **`StateAppRunning` flag**: read Steam's own `appmanifest_<appId>.acf` and check bit 6 of `StateFlags`. This works even when the reaper PID is hidden by Flatpak/Snap sandboxing, because it's set by Steam itself based on its internal state machine.

The discovery phase polls both signals every 500 ms for up to **120 seconds** (covers cold-start Steam booting from scratch). The first positive signal puts the launcher into the monitoring phase, which polls every second and only declares the game stopped after **5 consecutive idle polls** with no `AppId=<id>` PIDs. Exit detection is deliberately **PID-only** - the `StateAppRunning` flag is used for discovery only, not for deciding when the game has stopped.

`stop()` for Steam games does a comprehensive sweep: snapshots every PID with `AppId=<id>\0` in cmdline plus all of their descendants, sends `SIGTERM` to each PID and the corresponding process groups, waits 3 seconds, then sends `SIGKILL` to any survivors. This works whether or not discovery ever managed to attach to a reaper, so an orphan game can always be killed from the UI.

### Steam install detection

The appmanifest lookup walks all known Steam install paths (native, Flatpak `com.valvesoftware.Steam`, Snap, and Debian-packaged), then reads each install's `libraryfolders.vdf` to discover library folders on secondary drives. If the manifest still isn't found (Steam not installed in any standard location, or game not installed), monitoring falls back to PID-only detection - discovery still works as long as the cmdline scan finds something.

### Limitations

- Requires Steam to be installed (Steam doesn't have to be running - the 120 s window covers cold-start).
- If discovery times out at 120 s the launcher returns to the menu. The Steam app id is cleared, so subsequent stops won't sweep that app id; in practice this is the right call (the launcher gave up, the user moved on). If the game does eventually appear, it will run untracked. To handle this correctly the user can simply select the game and stop it again - `stop()` works against any in-flight `AppId=<id>` processes.
- `SIGSTOP`/`SIGCONT` for the in-game menu pause/resume targets the first AppId-matching process (typically the Steam reaper); child game processes may or may not honour the signal depending on the game.

---

## `executable`

Launches any binary directly.

```yaml
launcher:
  type: executable
  path: /usr/bin/my-game
  args:
    - "--fullscreen"
    - "--no-gui"
```

| Field | Type | Required | Description |
|---|---|---|---|
| `path` | string | yes | Absolute path to the executable |
| `args` | `string[]` | no | Arguments passed to the executable |

### How it works

The process is spawned directly into its own process group. stdout and stderr are captured and emitted as `game_log` Tauri events (visible in the terminal during dev). The launcher monitors the process and emits `game_stopped` when it exits. `SIGSTOP`/`SIGCONT` are sent to the whole process group for in-game menu pause/resume, so wrapper-script launches freeze the actual game rather than just the wrapper.

---

## `proton`

Runs a Windows `.exe` via Steam's Proton compatibility layer.

```yaml
launcher:
  type: proton
  exe: /media/games/MyGame/MyGame.exe
  prefix: /home/user/.proton/my-game    # optional
  extraEnv:
    DXVK_HUD: "fps"
    MANGOHUD: "1"
  extraArgs:
    - "--some-flag"
```

| Field | Type | Required | Description |
|---|---|---|---|
| `exe` | string | yes | Absolute path to the Windows executable |
| `prefix` | string | no | Custom Wine prefix directory. Defaults to `<prefixRoot>/<exe-filename>` |
| `extraEnv` | `Record<string, string>` | no | Extra environment variables for this game |
| `extraArgs` | `string[]` | no | Extra arguments passed after the exe path |

### Global Proton config (`runners.proton`)

| Field | Default | Description |
|---|---|---|
| `steamRoot` | `~/.steam/root` | Steam installation root |
| `version` | `"Proton - Experimental"` | Proton version; must be a directory under `steamRoot/steamapps/common/` |
| `prefixRoot` | `~/.proton` | Parent directory for per-game prefixes |

### How it works

The launcher sets `STEAM_COMPAT_DATA_PATH` to the prefix directory and `STEAM_COMPAT_CLIENT_INSTALL_PATH` to `steamRoot`, then runs:

```
<steamRoot>/steamapps/common/<version>/proton run <exe> [extraArgs]
```

The prefix directory is created automatically on first launch. The working directory is set to the parent of the exe path if it exists. `extraEnv` variables are merged into the process environment, but only names matching an allowlist of prefixes are accepted: `DXVK_`, `PROTON_`, `PROTONFIXES_`, `VKD3D_`, `VK_`, `WINE`, `STEAM_`, `MANGOHUD`, `SDL_`, `RADV_`, `MESA_`, `__GL`, `__NV_`, `GAMEMODE`, `GAMESCOPE_`. Variables outside the allowlist are dropped with a warning in the log.

---

## `pcsx2`

Launches a PlayStation 2 game via [PCSX2](https://pcsx2.net).

```yaml
launcher:
  type: pcsx2
  isoPath: /media/games/thps4.iso
  extraArgs:             # optional: overrides runners.pcsx2.defaultArgs entirely
    - "-bigpicture"
    - "-fullscreen"
```

| Field | Type | Required | Description |
|---|---|---|---|
| `isoPath` | string | yes | Absolute path to the game ISO |
| `extraArgs` | `string[]` | no | If set, **replaces** `runners.pcsx2.defaultArgs` for this game only |

### Global PCSX2 config (`runners.pcsx2`)

| Field | Default | Description |
|---|---|---|
| `appImage` | `pcsx2-qt` | Path to the PCSX2 binary or AppImage |
| `defaultArgs` | `["-bigpicture", "-fullscreen"]` | Args passed to every PCSX2 game unless a game sets `extraArgs` |

### How it works

The launcher runs:

```
<appImage> [extraArgs or defaultArgs] <isoPath>
```

Note that `extraArgs` is a **full override** - if a game sets `extraArgs`, `defaultArgs` is ignored entirely for that game. To add args on top of the defaults, duplicate the defaults in the game's `extraArgs`.

---

## `duckstation`

Launches a PlayStation 1 game via [DuckStation](https://www.duckstation.org).

```yaml
launcher:
  type: duckstation
  isoPath: /media/games/crash-bandicoot.bin
  extraArgs:                              # optional: overrides runners.duckstation.defaultArgs
    - "-fullscreen"
```

| Field | Type | Required | Description |
|---|---|---|---|
| `isoPath` | string | yes | Absolute path to the game image (`.bin`, `.iso`, `.img`, etc.) |
| `extraArgs` | `string[]` | no | If set, **replaces** `runners.duckstation.defaultArgs` for this game |

### Global DuckStation config (`runners.duckstation`)

| Field | Default | Description |
|---|---|---|
| `appImage` | `duckstation-qt` | Path to the DuckStation binary or AppImage |
| `defaultArgs` | `["-fullscreen"]` | Args passed to every DuckStation game unless a game sets `extraArgs` |

### How it works

The launcher runs:

```
<appImage> [extraArgs or defaultArgs] <isoPath>
```

`extraArgs` is a full replacement of `defaultArgs` when set. BIOS configuration is managed within DuckStation itself.

---

## Process lifecycle

### `executable` / `proton`

```
launch()
  ↓ spawn process
  ↓ capture stdout / stderr → emit game_log events
  ↓ emit game_started
  ↓ monitor process via child.wait()
  ↓ process exits
  ↓ emit game_stopped { exitCode }
  ↓ 200ms delay
  ↓ focus_launcher()
```

After the direct child exits, the watcher keeps polling the game's process group for up to **60 seconds** before emitting `game_stopped` - wrapper scripts and launchers that re-fork (Wine helpers, mono bootstrappers) would otherwise flip the launcher back to the menu while the actual game is still running. Survivors past the 60 s cap are killed.

### `pcsx2` / `duckstation`

These launchers use `/proc` scanning rather than monitoring a direct child, because the AppImage wrappers may re-fork internally and the spawned process exits immediately.

```
launch()
  ↓ spawn / open process
  ↓ emit game_started
  ↓ scan /proc for the target process (up to 15s)
  ↓ poll /proc/<pid> until it disappears
  ↓ emit game_stopped
  ↓ 200ms delay
  ↓ focus_launcher()
```

### `steam`

```
launch()
  ↓ xdg-open steam://rungameid/<appId>
  ↓ emit game_started, store current_steam_app_id
  ↓ discovery (≤ 120s, every 500ms):
  ↓     either a PID with cmdline containing AppId=<id>\0
  ↓     or appmanifest_<id>.acf StateAppRunning bit set
  ↓ monitoring (every 1s):
  ↓     consecutive 5x [no matching PIDs] → done (PID-only; ACF not consulted)
  ↓ emit game_stopped
  ↓ clear current_steam_app_id
  ↓ 200ms delay
  ↓ focus_launcher()

stop()  // Steam-specific path
  ↓ snapshot all PIDs with AppId=<id>\0 in cmdline + descendants
  ↓ SIGTERM each + each pgrp
  ↓ wait 3s
  ↓ SIGKILL survivors
```

### In-game menu (Guide button)

When the user presses the Guide/Home button while a game is running:

1. `SIGSTOP` is sent to the game's process group (executable/Proton launches), or to the Steam reaper / emulator process for the other launcher types.
2. The launcher window is raised to the foreground.
3. The in-game menu overlay appears.
4. User chooses **Resume**: `SIGCONT` is sent, then the game window is re-focused after a brief delay.
5. User chooses **Quit**: the process (or process tree) is killed with `SIGKILL`.
