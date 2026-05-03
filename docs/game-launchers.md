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

The launcher opens `steam://rungameid/<appId>` via `xdg-open`. Steam handles the actual launch. Because Steam does not give us a direct child process to monitor, the backend searches `/proc` for a Steam "reaper" process associated with the app ID. It polls for up to 15 seconds for the reaper to appear, then monitors it until it exits. When the reaper exits, `game_stopped` is emitted to the frontend.

### Limitations

- Requires Steam to already be running.
- The reaper detection scans `/proc` and may take a few seconds.
- `SIGSTOP`/`SIGCONT` for the in-game menu pause/resume targets the reaper process; child game processes may or may not honour the signal depending on the game.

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

The process is spawned directly. stdout and stderr are captured and emitted as `game_log` Tauri events (visible in the terminal during dev). The launcher monitors the process and emits `game_stopped` when it exits. `SIGSTOP`/`SIGCONT` are sent to the process PID for in-game menu pause/resume.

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

The prefix directory is created automatically on first launch. The working directory is set to the parent of the exe path if it exists. `extraEnv` variables are merged into the process environment.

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
| `defaultArgs` | `[]` | Args passed to every PCSX2 game unless a game sets `extraArgs` |

### How it works

The launcher runs:

```
<appImage> [extraArgs or defaultArgs] <isoPath>
```

Note that `extraArgs` is a **full override** — if a game sets `extraArgs`, `defaultArgs` is ignored entirely for that game. To add args on top of the defaults, duplicate the defaults in the game's `extraArgs`.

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

### `steam` / `pcsx2` / `duckstation`

These launchers use `/proc` scanning rather than monitoring a direct child, because the spawned process may exit immediately (Steam defers to a running instance; emulator AppImages may re-fork internally).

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

### In-game menu (Guide button)

When the user presses the Guide/Home button while a game is running:

1. `SIGSTOP` is sent to the game process (or Steam reaper / emulator process).
2. The launcher window is raised to the foreground.
3. The in-game menu overlay appears.
4. User chooses **Resume**: `SIGCONT` is sent, then the game window is re-focused after a brief delay.
5. User chooses **Quit**: the process (or process tree) is killed with `SIGKILL`.
