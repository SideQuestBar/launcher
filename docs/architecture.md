# Architecture

SideLauncher is a desktop application built with [Tauri](https://tauri.app). The frontend is written in [SolidJS](https://solidjs.com) and the backend is written in Rust.

## High-level overview

```
┌────────────────────────────────────────────────────────────┐
│  Frontend (SolidJS + WebKit)                               │
│  src/                                                      │
│  ├── App.tsx           Root component, event wiring        │
│  ├── store/            Reactive state                      │
│  ├── components/       UI components + per-file CSS modules│
│  ├── hooks/            Reactive hooks (idle, lifecycle, …) │
│  ├── lib/              dispatchAction, eventBus, markdown, │
│  │                     media, country helpers              │
│  ├── i18n/             en/de/fr dictionaries + countries   │
│  └── types/            TypeScript types                    │
└──────────────────────┬─────────────────────────────────────┘
                       │ Tauri IPC (invoke / emit)
┌──────────────────────▼─────────────────────────────────────┐
│  Backend (Rust)                                            │
│  src-tauri/src/                                            │
│  ├── main.rs           Binary entry point → lib::run()     │
│  ├── lib.rs            App setup, plugin reg, URI handlers │
│  ├── commands.rs       IPC command handlers                │
│  ├── config/           Config loader + serde structs       │
│  ├── games.rs          Game packages (games/<id>/) loader  │
│  ├── game_process/     Launch, stop, pause, resume         │
│  ├── controller.rs     Gamepad input (gilrs)               │
│  ├── mqtt/             Client, actions, discovery, state   │
│  ├── mqtt_state.rs     Shared cross-thread launcher state  │
│  ├── playtime.rs       Per-game total persistence          │
│  ├── remote/           Opt-in remote management (sync,     │
│  │                     boot-time apply, status, sessions)  │
│  ├── proc.rs           /proc PID lookups                   │
│  ├── steam.rs          Steam appmanifest discovery         │
│  ├── effects.rs        System actions (restart/reboot/off) │
│  ├── audio.rs          Default-sink volume via pactl       │
│  ├── util.rs           Mutex recovery + kill(2) helpers    │
│  ├── logging.rs        tauri-plugin-log configuration      │
│  ├── updater.rs        Auto-update (config-gated)          │
│  ├── system_updates/   OS updates: check, schedule         │
│  ├── autostart.rs      XDG autostart reconciliation        │
│  ├── window_utils.rs   Compositor-specific focus           │
│  └── types.rs          Shared Rust types                   │
└────────────────────────────────────────────────────────────┘
```

## Thread model

The launcher boots a small number of long-lived background threads / tasks
in addition to the main Tauri UI thread. They communicate with the
frontend via Tauri events and with each other via the shared
`SharedLauncherState` (mutex-guarded). The controller thread and the
foreground enforcer check the `shutdown: Arc<AtomicBool>` stored in
`AppState` between iterations so a clean exit can drain them - `lib.rs`
flips that flag during the Tauri `RunEvent::ExitRequested` handler and
gives them a brief window to wind down. The MQTT threads do **not** check
the flag; they live until the process exits.

| Thread / task | Lives in | Lifecycle | Owns | Talks back via | Shutdown |
|---|---|---|---|---|---|
| **gilrs controller polling** | `src-tauri/src/controller.rs::spawn_controller_thread` | Forever (one per launcher boot) | The `gilrs::Gilrs` handle and the per-pad rumble effect state. | Emits `controller_input`, `controller_connected`, `controller_disconnected` Tauri events on a 8 ms tick. | Checks `shutdown` between polls and exits the loop. |
| **MQTT client thread** | `src-tauri/src/mqtt/mod.rs::spawn_mqtt_thread` | Forever, but **conditional** - only spawned if `config.mqtt` is set. | The `rumqttc` synchronous `Client` / `Connection` pair, reconnect/backoff state (2, 4, 8, …, 60 s cap), and the outbound publish queue. | Mutates `SharedLauncherState` on inbound commands; emits Tauri events for frontend-facing effects (`ActionEffects`); publishes retained state, command acks, and the LWT availability topic. | Does **not** check `shutdown` - the thread runs until the process exits; the broker's LWT flips availability to `offline`. |
| **Foreground enforcement loop** | Closure inside `setup()` in `src-tauri/src/lib.rs` (release builds only) | Forever, but **release-only** - gated by `cfg(not(debug_assertions))` at the call site so dev builds never refocus your editor. | A reference to the shared state plus the compositor-specific focus helpers in `window_utils.rs`. | No frontend traffic - it operates on the OS window directly. | Sleeps 5 s between iterations, checks `shutdown` on every wake. Skips refocus while `gameRunning` is true (the game owns the foreground while it's up). |
| **Remote management** | `src-tauri/src/remote/mod.rs::Remote::start` | Forever, but **conditional** - only spawned when `remote.enabled: true` (and `url` / `token` are set). | The blocking reqwest client, the sync schedule (`syncIntervalMins`, retry backoff 30 s → 30 min) and the session-upload backoff. Spawns `remote-metrics` (system stats every `metricsIntervalSecs`, `remote/metrics.rs`). Also uploads the incident outbox (`remote/incidents.rs`: failed launches, game crashes, launcher errors - appended where they happen, never from this thread). | Talks to the web platform only (`GET /deployment`, `GET /blobs/…`, `POST /status`, `POST /sessions`, `POST /metrics`, `POST /incidents`); writes under `<appdata>/remote/` and `games/.remote-staging/`. Applies a staged deployment to `games/` as soon as no game is being played (`GameProcessManager::while_idle`, which holds launches off meanwhile) and reloads the library. | Does **not** check `shutdown`; it blocks on its command channel between jobs and dies with the process. A download cut off this way resumes from its `.part` file next time. |
| **Library watch** | `src-tauri/src/library_watch.rs::spawn` | Forever (one per launcher boot). | An inotify instance on `games/`, each package folder and its `screenshots/` / `launch/` folders, rebuilt after every reload. | `LibraryStore::reload` once the folder has been still for 1.5 s (10 s at most); the store tells its listeners - `library_changed` to the frontend, MQTT discovery, the remote status report - only when something changed. | Checks `shutdown` every second. |
| **Webview watchdog** | `src-tauri/src/webview_watchdog.rs::spawn` | Forever (one per launcher boot). | The time of the page's last `ui_heartbeat` (sent every 5 s by `App.tsx`), the reason WebKit gave when the web process ended (`web-process-terminated`), what was on screen (the page describes it with the heartbeat, at every change) and the measurements of the web process (`webview_report.rs`, every 15 s). | Ends what is left of the WebKit processes and restarts the launcher (`ActionEffects::restart_launcher`, then `exec` of the same binary if the main thread is stuck too) when the web process ended or the page was silent for 90 s (180 s for the first heartbeat after boot). Idle while a game is played or a `cmd/open_url` page is open - not while the game waits behind the in-game menu, the idle prompt or a lock, which need the page: the restart then [closes the game](mqtt.md#commands) first; at most 3 restarts in 30 minutes (counted in `$XDG_RUNTIME_DIR/sidequest-launcher-webview-restarts.txt`), after which it leaves the page alone for another 30. Logs an error for each (a launcher incident on the platform) with a [crash report](#when-the-page-crashes), and the web process's memory every 30 minutes. Hang detection is off in dev builds. | Checks `shutdown` every 5 s. |
| **System updates** | `src-tauri/src/system_updates/mod.rs::Worker::spawn` | Forever (one per launcher boot); does nothing with `systemUpdates.mode: off` until an update is asked for. | The check schedule, the last result (`<appdata>/system-updates.json`) and the root helper's services, which it starts with `systemctl` (see [system-updates.md](system-updates.md)). | The status report (`SystemUpdates::on_change`), a toast and `lock_changed` before the machine restarts. | None - it blocks on its channel for at most a minute; the services run on without it. |
| **Launcher updates** | `src-tauri/src/updater.rs::LauncherUpdates` | **One-shot** Tokio tasks: the check at start (spawned in dev and release builds alike; a no-op unless `updater.enabled: true`) and one per MQTT `cmd/check_launcher_update` / `cmd/launcher_update`, one at a time. | The Tauri updater handle, the channel-aware endpoint URL and what the last check and installation came to (`Report`, in memory). | The status report (`LauncherUpdates::on_change`: available version, download progress, the version waiting for a restart) and the log; there is no frontend updater UI. | No loop to shut down - a task finishes after the check or the installation (the one at start then restarts the process, unless a game runs). |

The Tauri UI thread owns everything else: every `#[tauri::command]` runs
on it, the SolidJS frontend talks to it via `invoke` / `emit`, and the
custom URI schemes (`game-asset://`, `app-asset://`) are served from it.

## Data flows

### Startup

```
config/mod.rs    load config.yaml (launcher settings + categories)
  ↓
remote/          only with remote.enabled: apply a staged deployment
                 (swap games/<id> folders, or put back missing files in a
                 damaged one, journaled) - later, from the remote thread, if a
                 package still holds the save files of a game that was cut
                 off - and use the applied deployment's categories instead of
                 config.yaml's
  ↓
games.rs         scan games/<id>/manifest.yaml next to the config,
                 auto-detect cover/background/logo/screenshots/launch
                 images, resolve category game ids
  ↓
lib.rs           seed AppState (library: LibraryStore, games_dir, ui_config)
  ↓
commands.rs      get_games / get_categories / get_ui_config
  ↓
App.tsx          setData(), setUiConfig()
  ↓
store/           reactive state drives the carousel render
```

### Library reload

```
library_watch.rs   a package folder changed in games/ (inotify, debounced)
   or remote/      a staged deployment was applied while the launcher runs
  ↓
library.rs         LibraryStore::reload: scan again (games.rs), compare
  ↓                with the last scan - nothing more if nothing changed
listeners          frontend `library_changed`, MQTT discovery republished,
                   remote status report + players' personal games
  ↓
App.tsx            get_games / get_categories, preload the new artwork,
                   reloadData() - the selected tab, game and picker stay.
                   A launch countdown is cancelled if the launch options
                   of its game changed: a launch goes by their numbers
```

Asset URLs carry `?v=<size>-<mtime>` (`games.rs::asset_url`), so an image
replaced under the same name is never served from the webview's cache.

### Game launch

```
User presses A / Enter
  ↓                           (several launch options → picker row first;
  ↓                            the player chooses one, A confirms)
App.tsx                       invoke("launch_game", { id, option, slot })
  ↓
commands.rs                   launch_game() → game.launch_options[option]
  ↓                           → game_process.launch_exclusive: one launch at a
  ↓                             time (screen and MQTT alike) - running check,
  ↓                             memory_cards::prepare_launch (shared / preset /
  ↓                             personal slot; save files: own / new / preset /
  ↓                             common save), game_process.launch(...)
  ↓
game_process/launchers.rs     spawn process, monitor stdout/stderr
  ↓ emit
"game_started"                App.tsx setGameRunning(true)
"game_stopped"                App.tsx setGameRunning(false)
```

### Restarting a game

Only for a launch option with `restartable: true` (`game_started` says so).

```
In-game menu → Restart game → confirmation (ExitGameDialog, variant `restart`)
  ↓
App.tsx                       invoke("restart_game") → closing screen
  ↓
game_process/mod.rs           restart(): marks the session's LaunchRequest, kills the game
  ↓
game_process/launchers.rs     the watcher thread ends the session as usual (playtime,
  ↓                             saves, memory cards, session log)
  ↓ emit
"game_stopped" {restarting}   App.tsx → launching screen instead of the carousel
  ↓                           after_session(): waits (10 s at most) until no process of
  ↓                             the closed game is left
launch.rs                     restart(): the same LaunchRequest through
  ↓ emit                        game_process.relaunch_exclusive
"game_started"                or "game_restart_failed" → back to the carousel
```

From the end of the first session to the end of the second launch `restarting` is set: other
launches are refused and packages don't change on disk. Closing the game for good (`stop()`, e.g.
MQTT `close_game`) before it is up again calls the restart off.

All tries are one session: `SessionTracker::carry_over` collects their play times for the record
(`durationSecs` is their sum, `tries` lists them) the platform gets when the game is closed for good (or doesn't come back), `usePlaytime` does it for
the in-game menu.

### Controller input

```
hardware event
  ↓
controller.rs    gilrs poll loop (8ms)
  ↓ emit
"controller_input"  { action, gamepad_id }
  ↓
App.tsx          dispatch action → store mutations
```

### Remote management (opt-in)

`src-tauri/src/remote/` connects the cabinet to the SideQuest Launcher Web platform (SideQuest-only, not open source): it stages deployed packages in the background, applies them before `load_library` at startup or, while the launcher runs, as soon as no game is being played (then reloads the library), and reports status and game sessions. Its design and configuration are documented with the platform; with `remote.enabled` off (the default) none of it runs.

### MQTT remote control

```
MQTT broker
  ↓ subscribe
mqtt/mod.rs          rumqttc client thread
  ↓
mqtt/actions.rs      handle_message() → dispatch
  ↓
game_process / app_handle.emit / shared state
  ↓
Frontend reacts to emitted Tauri events
```

### When the page crashes

WebKit only says that the web process ended, not why. The watchdog therefore logs two errors, both of
which become incidents with remote management on:

1. **Right away** - `webview: the web process crashed - restarting the launcher`, with the state it
   crashed in (`webview_report.rs::Recorder`): how long it ran; its memory, open files by kind (with
   the soft limit), memory maps, threads and CPU use, last measured at most 15 s before the end, and
   how they developed since it started; graphics memory; versions of WebKitGTK, the kernel and the
   NVIDIA driver; the last things on screen; the last lines of the log. A page that hangs gets the
   same report.
2. **From the next launcher**, once `systemd-coredump` has recorded the crash (up to a minute later,
   five at most) - `webview: the web process crashed with SIGSEGV in thread …`, with the stack trace,
   the memory and open files at that very moment, and what the GPU driver, the kernel and WebKit wrote
   to the journal around it. `<appdata>/webview-crash.json` holds what to look for in the meantime.
   `… ended without a crash record` means the process was killed from outside (out of memory) or that
   the record can't be read, and says which.

The second one needs read access to the system journal, which `setup-machine.sh` gives the cabinet
user. On a machine set up before that: `sudo usermod -aG systemd-journal <user>`, then reboot.

Frames without a function name (`n/a (libwebkit2gtk-4.1.so.0 + 0x15adfba)`) can be resolved on any
machine with the same package version: `coredumpctl debug <pid>` on the cabinet, or `gdb` with
`debuginfod` on the library.

### Files leaked by the NVIDIA driver

NVIDIA's 580 driver never closes the file behind a GPU fence (`sync_file`) when WebKit waits for it
in a certain order ([WebKit bug 332147](https://bugs.webkit.org/show_bug.cgi?id=332147)). The web
process collects them while the page animates - hundreds a minute when someone scrolls through the
carousel - and at the usual limit of 1024 open files drawing stops for good, with one CPU core at
100 %. WebKitGTK avoids it since 2.54.4. **The AppImage carries the WebKitGTK of the system it was built
on**, so what is installed on the cabinet makes no difference. That is why the workflows build in an
Arch Linux container, and refuse to with an older WebKitGTK (`.github/actions/setup-build`).

Should files pile up all the same, for this or another reason:

- `webview_report.rs` raises the web process's own limit to 524 288 (`prlimit`) as soon as it finds
  it. The launcher's limit stays as it is, since games would inherit it.
- `webview_watchdog.rs` restarts the launcher during the idle slideshow once the web process has
  20 000 files open: unless the launcher is locked or restricted to a game or category (a restart
  lifts that), or an update of it is being installed. This is a
  warning in the log, not an incident.

At the limit the page either freezes or crashes with SIGTRAP and `Creating pipes for GWakeup: Too many
open files` in the journal, whichever comes first. A restart hands no open files on to the next
launcher (`util::keep_open_files_private`), so that one starts with all its room.

`ui.softwareRendering: true` avoids the leak too, but the UI is slow with it.

## State management

The frontend uses SolidJS's built-in reactive store (`createStore` from `solid-js/store`). All state lives in a single `LauncherState` object provided via context from `LauncherStoreProvider` (`src/store/index.tsx`). Components read from `state` and write through `actions`. In development mode every state mutation is logged to the browser console.

Key state fields:

| Field | Type | Purpose |
|---|---|---|
| `view` | `'loading' \| 'main' \| 'settings' \| 'media' \| 'playing' \| 'easter-egg'` | Which top-level view is shown. `playing` is the consolidated in-game view (covers launching / playing / exiting). |
| `games` | `Game[]` | Every valid game package, sorted by id |
| `categories` | `Category[]` | Category tabs in config order; each holds the ordered `gameIds` it shows (a game may be in several). With no configured categories the frontend shows one implicit "All games" tab. |
| `selectedCategoryId` | `string` | Active category tab |
| `selectedGameIndex` | `number` | Cursor within the filtered game list |
| `gameRunning` | `boolean` | Whether a game process is active |
| `onlyGameId` | `string \| null` | Kiosk single-game restriction. When set, the carousel and category strip are hidden and the slideshow is disabled. Read it with `onlyGame(state)`: while that game isn't there, nothing is restricted. |
| `lockedCategoryId` | `string \| null` | Kiosk single-category restriction (set via MQTT). When set, the category-cycle controls and tab strip are hidden, `selectGameById` refuses to leave the category, and the slideshow is scoped to that category's games. |
| `locked` | `boolean` | Input lock (set via MQTT) |
| `launchingGame` | `Game \| null` | Game currently in the pre-launch countdown |
| `launching` | `boolean` | True between countdown completion and `game_started` (drives the launching display inside the playing view) |
| `ingameMenuActive` | `boolean` | Whether the consolidated in-game menu is open inside the playing view |

## Custom URI schemes: `game-asset://` and `app-asset://`

Local assets are served via two custom Tauri URI schemes registered at startup in `lib.rs`. `game-asset://` resolves under the games directory (`games/` next to the loaded `config.yaml`, kept in `AppState::games_dir`), `app-asset://` under the app data directory. For `game-asset://` the sandbox is the requested package's own folder, not the whole games directory: the first path segment must be a valid game id (`game_asset_location` in `lib.rs`), so a symlink in one package can't serve a sibling's files and non-package folders such as `.remote-staging/` are unreachable. Both reject path-traversal (`..`) before touching the filesystem. The sandbox check is then made against the **open file handle** rather than a path: the handler opens the file, reads back the real path via `/proc/self/fd/<n>`, and only then verifies it lives under the (canonicalised) base directory and reads the bytes from that same handle. Checking a path and reading it afterwards would leave a window in which a local writer could swap the path for a symlink pointing outside the sandbox.

```
game-asset://games/<game-id>/<filename>
  ↓
<dir of config.yaml>/games/<game-id>/<filename>
(normally ~/.local/share/bar.side-quest.launcher/games/…)

app-asset://<filename>
  ↓
~/.local/share/bar.side-quest.launcher/<filename>
```

A `game-asset://` URL with `?thumb=<px>` (32-2048) returns a copy of the image whose short side is `<px>` pixels (`thumbnails.rs`). The carousel and launch-option tiles use it (`tileImageUrl` in `src/lib/media.ts`): the webview decodes an image at full size whenever its tile scrolls into view, and a 2000 × 2000 cover costs tens of milliseconds there, in the middle of the selection animation. Copies are made with gdk-pixbuf on a thread of their own (the boot-time preload asks for all of them behind the loading screen) and cached in `<appdata>/cache/thumbnails/`, keyed by the source's path, size and modification time; the folder can be deleted at any time. Images that are already small, animated (GIF), vector (SVG) or in a format gdk-pixbuf has no loader for are served unchanged. The Vite dev route has no such copies and serves the original.

`game-asset://` URLs are generated by the package loader (`games.rs`) for the images it discovers - manifests never contain URLs - and by the markdown renderer for images in a game's `help.md`: `renderMarkdown(md, { gameId })` (`src/lib/markdown.ts`) accepts only package-relative image paths (`map.gif`, `help/map.png`; SVG/JPEG/PNG/GIF/WebP, validated by `packageImagePath` in `src/lib/packagePath.ts`), rewrites them to `game-asset://games/<id>/…`, and drops every other image source (URLs, absolute paths, `..`, `srcset`). `app-asset://` serves launcher-wide branding from the appdata root (e.g. a notch logo placed next to `config.yaml`).

The handler returns file bytes with the appropriate MIME type, a 403 for traversal attempts or non-media extensions (only `png`/`jpg`/`jpeg`/`gif`/`webp`/`avif`/`bmp`/`svg` are served - `config.yaml`, `playtime.json`, and logs are never reachable), or a 404 if the file does not exist. The frontend falls back to `public/default-cover.png` for missing cover art.

SVG is in the allowlist even though an SVG can carry `<script>`. That is safe because the CSP grants these schemes in `img-src`/`media-src` only, and scripts never execute inside an `<img>`. To keep it safe if the document ever navigates to or embeds an asset URL directly, every response also carries `X-Content-Type-Options: nosniff` and `Content-Security-Policy: default-src 'none'; sandbox`.

### Dev builds: `/__app-data` instead of the schemes

WebKitGTK 2.54+ refuses to display a custom-scheme image on a page served over `http://` ("Unsafe attempt to load URL … Domains, protocols and ports must match"; [tauri#16201](https://github.com/tauri-apps/tauri/issues/16201)). Under `tauri dev` the page comes from the Vite server at `http://localhost:1420`, so every `game-asset://` / `app-asset://` image would be blocked before the request reached the Rust handler. No `WebKitSecurityManager` registration lifts the check.

In dev builds only, the frontend therefore rewrites asset URLs onto a same-origin route (`resolveAssetUrl` in `src/lib/media.ts`, applied to games and the UI config when they load, at boot and on every library reload, and to `<img>` sources in rendered markdown):

```
game-asset://games/<game-id>/<filename>  →  /__app-data/games/<game-id>/<filename>
app-asset://<filename>                   →  /__app-data/<filename>
```

A dev-server-only Vite plugin (`scripts/vite-dev-assets.ts`) serves that route - `/__app-data/games/…` from the same games directory the backend uses (`./games` when a dev `./config.yaml` exists in the working directory, else `<appDataDir>/games`), everything else from the app data directory - with the same rules as the Rust handler: no `..`, the real path must stay under the base (the package folder for `/__app-data/games/<id>/…`), media extensions only, same hardening headers. Production builds load the page from `tauri://localhost`, which WebKitGTK still lets display custom-scheme images, so they keep the scheme URLs and the Rust handler unchanged.

### Navigation guard

The webview is not allowed to leave the launcher's own pages. A small plugin in `lib.rs` (`navigation_guard`) rejects every navigation whose target is not the bundled frontend (`tauri://localhost`) or, in dev builds, the Vite dev server. Links rendered from help pages, game descriptions and the licenses table are therefore inert: on a cabinet there is no browser chrome to come back with, so following one would strand the launcher on that website. Blocked attempts are logged at `warn`.

## Key component roles

| Component | Role |
|---|---|
| `App.tsx` | Root: initialises state, wires all Tauri event listeners, dispatches keyboard/controller input |
| `GameCarousel` | Row of game covers with the selected one enlarged on the left page margin; category tabs (pills, flanked by the LB / RB glyphs that cycle them) |
| `CenterPanel` | The selected game's hero text, set straight on the background (no card): logo or title, developer, year / country / players, tags, scrollable description; plus the QR card |
| `MediaOverlay` | Full-screen screenshot browser. Each `screenshotUrls` entry (from the package's `screenshots/` folder) is rendered through a plain `<img>` tag. |
| `IdleOverlay` | Kiosk-style screensaver. Cycles through the categorised games in randomly-shuffled order and renders a full-screen slide per game (random screenshot with subtle Ken Burns pan, logo or title, developer/publisher credit, release year, country, player count, tags, description excerpt) with a constant bottom label. Any input dismisses it; the dismiss handler reports the on-screen game id back to App.tsx so the carousel can be navigated to that game. Disabled in `only_game` mode. |
| `SettingsMenu` | Modal with Help, About, volume / vibration preferences, and system shutdown/restart. The UI language comes from `ui.language`; there is no picker. |
| `PlayingView` | Consolidated full-screen view for an active game session. Internally chooses between three displays based on a `phase` prop (`launching` / `playing` / `exiting`) and hosts the in-game menu (Resume, Settings, Help, About game, Close Game) plus per-game help (controller layout + the package's `help.md`, falling back to the general help) and about-game subviews. |
| `ExitGameDialog` | Shared modal used for the explicit confirmation to exit or restart the game (no countdown) and for the in-game idle "still there?" prompt (with a `countdownSecs` prop). The visual design is identical; only the heading, the danger button and the optional countdown line change. |
| `LaunchCountdown` | Pre-launch countdown (the game's cover, title, chosen launch option) with cancel option |
| `ControlHint` | Reusable on-screen Xbox button icon + label |
| `TopNotch` | Optional branding pill anchored to the top-centre of the screen - image, text, or both. Configured via `ui.notch`. |
| `BottomBar` | Footer with controller count indicator, clock, and control hints |
| `Background` | Dual-layer full-screen background with crossfade transitions, under a scrim that darkens only the left column, the bottom third and a thin top band |
| `LockOverlay` | Full-screen overlay shown when the launcher is locked via MQTT |
| `LoadingScreen` | Initial splash shown while the frontend is fetching games, categories, and ui-config |
| `EasterEggOverlay` | Hidden full-screen overlay revealed by a Konami-style sequence - pure flavour |

The `MediaOverlay` and `IdleOverlay` both render screenshots through plain `<img>` tags. `IdleOverlay` adds a Ken Burns pan/zoom and crossfade between slides; `src/lib/media.ts` exposes a thin `classifyMedia` wrapper that today only returns `{ kind: 'image', url }`.
