# Game Launcher Types

Every game package's `manifest.yaml` lists one or more **launch options** under `launchers` (see [game-packages.md](game-packages.md#launch-options-launchers)). Each option's `type` selects how the game is started; there are five types. The snippets below show a single entry of that list.

```yaml
launchers:
  - label: Story mode            # label + description only matter with several options
    description: The full campaign.
    type: steam
    appId: 504230
```

With one entry the game starts as soon as the player presses **A**; with several, the player first picks one from a row of tiles (`launch/<n>.jpg`). Over MQTT, `launch_game` takes an optional 1-based `launchOption` (see [mqtt.md](mqtt.md)).

### Paths

Paths in a manifest are scoped to **the game package**: they are written relative to the package folder and can never point anywhere else on the cabinet.

- `isoPath` (pcsx2, duckstation) and `exe` (proton): `mygame.iso` → `<package>/mygame.iso`, `bin/mygame.exe` → `<package>/bin/mygame.exe`.
- `path` (executable): relative with a `/` → `<package>/<path>`; a bare name (`run.sh`) → `<package>/run.sh` if the package contains that file, otherwise looked up on `$PATH` (`retroarch`).
- `workingDir` (executable): relative → `<package>/<path>`.
- Absolute paths, `~` and `..` segments are an error, as is a symlink inside the package that resolves outside it; the package is skipped and the reason logged (`resolve_launcher_paths` in `games.rs`). A leading `./` is accepted.

---

## `steam`

Launches a Steam game by its app ID.

```yaml
- type: steam
  appId: 504230
```

| Field | Type | Required | Description |
|---|---|---|---|
| `appId` | integer | yes | Steam application ID (visible in the store URL) |
| `args` | list of strings | no | Launch parameters, e.g. `["-novid", "-windowed"]`. Steam adds them after the launch options set for the game in the Steam client. |

### How it works

The launcher opens `steam://rungameid/<appId>` via `xdg-open`. With `args`, it runs `steam -applaunch <appId> <args…>` instead: Steam asks for confirmation before running a `steam://run/<appId>//<args>` URL with parameters, which nobody can answer on a cabinet. That needs the `steam` command on `PATH` (Steam from the distribution or Valve's package, not the Flatpak). Steam handles the actual launch. Because Steam does not give us a direct child process to monitor, the backend tracks the game using two independent signals, with a generous cold-start window:

1. **Cmdline scan**: poll `/proc` for any process whose `cmdline` contains `AppId=<appId>\0` (NUL-terminated to avoid prefix collisions like `AppId=4801` matching `AppId=480`). Catches the Steam reaper, `pressure-vessel-wrap`, and any other Steam helper that argv-stamps the app id.
2. **`StateAppRunning` flag**: read Steam's own `appmanifest_<appId>.acf` and check bit 6 of `StateFlags`. This works even when the reaper PID is hidden by Flatpak/Snap sandboxing, because it's set by Steam itself based on its internal state machine. A power cut during the game can leave it set, so a flag from before the launch counts only once Steam has cleared it.

The discovery phase polls both signals every 500 ms with **no deadline**: Steam may cold-boot or sit installing an update for many minutes before the game actually starts, and a timeout would flip the launcher back to the menu while the game later comes up untracked. A heartbeat is logged every 30 seconds while waiting, and the user can always cancel via the in-game menu (Guide → Close Game), which aborts discovery within one poll interval. The first positive signal puts the launcher into the monitoring phase, which polls every second and only declares the game stopped after **5 consecutive idle polls** with no `AppId=<id>` PIDs. Exit detection is deliberately **PID-only** - the `StateAppRunning` flag is used for discovery only, not for deciding when the game has stopped.

`stop()` for Steam games does a comprehensive sweep: snapshots every PID with `AppId=<id>\0` in cmdline plus all of their descendants, sends `SIGTERM` to each PID and the corresponding process groups, then returns. A background thread waits 3 seconds and sends `SIGKILL` to any survivors - the caller (a Tauri command handler or the MQTT thread) is never blocked for the grace period, and "the game is gone" is signalled by the watcher's `game_stopped` event rather than by `stop()` returning. The watcher ends the session only once every process that got the signals has ended (10 seconds at most): a game that saves when it is told to quit is done before its [saved progression](game-packages.md#saved-progression-saves) is collected. This works whether or not discovery ever managed to attach to a reaper, so an orphan game can always be killed from the UI.

### Steam install detection

The appmanifest lookup walks all known Steam install paths (native, Flatpak `com.valvesoftware.Steam`, Snap, and Debian-packaged), then reads each install's `libraryfolders.vdf` to discover library folders on secondary drives. If the manifest still isn't found (Steam not installed in any standard location, or game not installed), monitoring falls back to PID-only detection - discovery still works as long as the cmdline scan finds something.

### Limitations

- Requires Steam to be installed (Steam doesn't have to be running - discovery has no deadline, so cold-start and pre-launch updates are covered).
- If the game never actually starts (wrong app id, dismissed Steam dialog, …) the launcher stays in the Playing view until the user cancels via the in-game menu (Guide → Close Game). The cancel aborts discovery within 500 ms and closes any `AppId=<id>` processes that did appear. Steam itself goes on with a launch it was asked for, so for another 30 minutes the launcher closes the game should it come up after all, unless it is launched again. The in-game idle auto-close prompt (if enabled) is the backstop for a launch nobody is waiting on.
- The in-game menu, the idle prompt and a lock freeze (`SIGSTOP`) every process with `AppId=<id>` in its cmdline and everything it started. With the Flatpak or Snap version of Steam those can be out of sight: the game then keeps running behind the menu.

---

## `executable`

Launches any binary directly.

```yaml
- type: executable
  path: bin/my-game
  args:
    - "--fullscreen"
    - "--no-gui"
```

| Field | Type | Required | Description |
|---|---|---|---|
| `path` | string | yes | Executable to run - relative to the package, or a bare command name on `$PATH` (see [Paths](#paths)) |
| `args` | `string[]` | no | Arguments passed to the executable |
| `workingDir` | string | no | Working directory (relative → inside the package). Defaults to the executable's folder when the executable is shipped in the package; otherwise inherited from the launcher |

### How it works

The process is spawned directly into its own process group. stdout and stderr are captured and written to the shared log pipeline (visible in the terminal during dev). The launcher monitors the process and emits `game_stopped` when it exits. `SIGSTOP`/`SIGCONT` are sent to the whole process group and to everything that carries the launch's tag (see [Process lifecycle](#executable--proton)) for in-game menu pause/resume, so wrapper-script and Proton launches freeze the actual game rather than just the wrapper.

The program gets the paths of the station's emulators as `SIDELAUNCHER_PCSX2`, `SIDELAUNCHER_PCSX2_INI`, `SIDELAUNCHER_DUCKSTATION` and `SIDELAUNCHER_DUCKSTATION_INI` (`runners.*.appImage` / `settingsIni`, `~` expanded), next to the `SIDEQUEST_*` variables: a script can so run an emulator on its own terms, with its own data folder, and report a score through the game API.

---

## `proton`

Runs a Windows `.exe` via Steam's Proton compatibility layer.

```yaml
- type: proton
  exe: bin/MyGame.exe
  prefix: /home/user/.proton/my-game    # optional
  extraEnv:
    DXVK_HUD: "fps"
    MANGOHUD: "1"
  extraArgs:
    - "--some-flag"
```

| Field | Type | Required | Description |
|---|---|---|---|
| `exe` | string | yes | Path to the Windows executable, relative to the package |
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
- type: pcsx2
  isoPath: thps4.iso
  extraArgs:             # optional: overrides runners.pcsx2.defaultArgs entirely
    - "-bigpicture"
    - "-fullscreen"
```

| Field | Type | Required | Description |
|---|---|---|---|
| `isoPath` | string | yes | Path to the game ISO, relative to the package |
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
- type: duckstation
  isoPath: crash-bandicoot.bin
  extraArgs:                              # optional: overrides runners.duckstation.defaultArgs
    - "-batch"
    - "-fullscreen"
```

| Field | Type | Required | Description |
|---|---|---|---|
| `isoPath` | string | yes | Path to the game image (`.bin`, `.iso`, `.img`, etc.), relative to the package |
| `extraArgs` | `string[]` | no | If set, **replaces** `runners.duckstation.defaultArgs` for this game |

### Global DuckStation config (`runners.duckstation`)

| Field | Default | Description |
|---|---|---|
| `appImage` | `duckstation-qt` | Path to the DuckStation binary or AppImage |
| `defaultArgs` | `["-batch", "-fullscreen"]` | Args passed to every DuckStation game unless a game sets `extraArgs` |

### How it works

The launcher runs:

```
<appImage> [extraArgs or defaultArgs] -- <isoPath>
```

DuckStation documents its command line as `[parameters] [--] [boot filename]`, so the disc path is **always** passed after a `--` separator. Without it, a path containing spaces or a leading dash is not recognised as the disc to boot and DuckStation comes up sitting on its own UI instead of starting the game. The separator is added automatically regardless of `extraArgs`/`defaultArgs`.

`-batch` is included in the defaults so DuckStation exits when the game is powered off and the launcher regains focus and returns to the carousel — without it DuckStation stays open on its own screen after you quit the game. `extraArgs` is a full replacement of `defaultArgs` when set, so include `-batch` yourself if you override it. BIOS configuration is managed within DuckStation itself.

---

## Spawned-process environment

Every launched game inherits the launcher's environment **minus** a small set of
runtime variables that a bundle/AppImage exports for its own use:
`LD_LIBRARY_PATH`, `LD_PRELOAD`, `APPDIR`, `APPIMAGE`, `ARGV0`, `OWD`. When the
launcher itself runs from an AppImage or Tauri bundle these point at the
launcher's own libraries; left in place they make a spawned game (especially an
emulator AppImage) resolve the launcher's libraries instead of its own, which
shows up as a dynamic-linker crash such as `undefined symbol: png_get_num_frames`.
Stripping them lets each game start from a clean library search path. This is why
an emulator can launch fine from a terminal but fail when started by the launcher.

The AppImage also points other variables into its mount: `PYTHONHOME`,
`PYTHONPATH`, `PATH`, `XDG_DATA_DIRS`, `GSETTINGS_SCHEMA_DIR`, `GTK_PATH`,
`GDK_PIXBUF_MODULE_FILE`, … Proton's `proton` script is Python, so with them it
fails before the game starts (`Fatal Python error: Failed to import encodings
module`). Every inherited variable therefore loses its entries inside an AppImage
(the running one's `APPDIR`, any `/tmp/.mount_*` or `/tmp/appimage_extracted_*`,
including mounts of an earlier launcher instance that restarted itself), and a
variable left with nothing is removed: `PATH` and `XDG_DATA_DIRS` go back to the
system's entries, `PYTHONHOME` disappears. Variables a launch option sets itself
(Proton's `STEAM_COMPAT_*`, `extraEnv`) are not touched. The same clean environment
is used for `xdg-open` (a Steam game started while Steam isn't running yet), the
kiosk browser and the screenshot command (`sanitize_child_env` in `util.rs`).

---

## Process lifecycle

### `executable` / `proton`

```
launch()
  ↓ spawn process
  ↓ capture stdout / stderr → write to the log pipeline
  ↓ emit game_started
  ↓ monitor process via child.wait()
  ↓ process exits
  ↓ emit game_stopped { exitCode, restarting }
  ↓ 200ms delay
  ↓ focus_launcher()
```

After the direct child exits, the watcher keeps polling the game's process group for up to **60 seconds** before emitting `game_stopped` - wrapper scripts and launchers that re-fork (Wine helpers, mono bootstrappers) would otherwise flip the launcher back to the menu while the actual game is still running. Survivors past the 60 s cap are killed.

A Windows `.exe` that only starts the real game and exits, within 3 minutes of the launch, doesn't end the session: it lasts, without a cap, for as long as a Windows program of the game runs. Programs of the prefix itself (`C:\windows\…`), Proton's Xalia and crash reporters (`*crash*.exe`) don't count. After more than 3 minutes the exit ends the session at once, so that a helper that hangs can't keep the cabinet in a finished game.

Every executable / Proton launch carries a unique `SIDELAUNCHER_GAME=<launcher pid>-<nanos>` environment variable, inherited by everything the game starts. Wine `setsid()`s and double-forks wineserver and the Windows game itself, so they leave both the process group and the process tree; `stop()` (and the 60 s cap) therefore also find processes by that variable in `/proc/<pid>/environ`, send them `SIGTERM` - wineserver writes the prefix's registry on it - and `SIGKILL` whatever still carries it 3 seconds later, from a background thread. The process the launcher started itself, and its process group, get `SIGKILL` right away: a native Linux game has no time to react. The session ends once they are all gone (10 seconds at most). Pausing and resuming reach them the same way, and *Resume* looks for the game's window among them.

### `pcsx2` / `duckstation`

These launchers use `/proc` scanning rather than monitoring a direct child, because the AppImage wrappers may re-fork internally and the spawned process exits immediately. The scan has **no deadline** - first-run AppImage/FUSE extraction or a slow disk can push emulator startup past any small timeout - and polls a cancel flag every 500 ms, so the user can always back out via the in-game menu (Guide → Close Game); a cancel also sweeps any emulator process that appeared in the race window. The emulator's own stdout/stderr are captured and written to the log, so a boot that fails immediately - missing BIOS, an unreadable disc image, or an AppImage/FUSE error - is visible in the log rather than silent.

```
launch()
  ↓ spawn / open process
  ↓ emit game_started
  ↓ scan /proc for the target process (no deadline, cancellable via Close Game)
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
  ↓ discovery (no deadline, every 500ms, cancellable via Close Game):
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
  ↓ return (caller is not blocked)
  ↓ background thread: wait 3s → SIGKILL survivors
  ↓ watcher: wait until all of them are gone (10s at most) → emit game_stopped
```

### In-game menu (Guide button)

When the user presses the Guide/Home button while a game is running:

1. `SIGSTOP` is sent to the game's process group and to every process with the launch's tag (executable/Proton launches), to Steam's wrapper processes and everything they started (Steam), or to the emulator process.
2. The launcher window is raised to the foreground.
3. The in-game menu overlay appears.
4. User chooses **Resume**: `SIGCONT` is sent, then the game window is re-focused after a brief delay.
5. User chooses **Close Game**: the game is stopped as described above for its launch type; a frozen process gets `SIGCONT` with its `SIGTERM`, so that it can act on it.
