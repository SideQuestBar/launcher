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
│  ├── theme/            PandaCSS tokens, recipes            │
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
│  ├── game_process/     Launch, stop, pause, resume         │
│  ├── controller.rs     Gamepad input (gilrs)               │
│  ├── mqtt/             Client, actions, discovery, state   │
│  ├── mqtt_state.rs     Shared cross-thread launcher state  │
│  ├── playtime.rs       Per-game total persistence          │
│  ├── proc.rs           /proc PID lookups                   │
│  ├── steam.rs          Steam appmanifest discovery         │
│  ├── effects.rs        Frontend-facing side-effects        │
│  ├── logging.rs        tauri-plugin-log configuration      │
│  ├── updater.rs        Auto-update (release builds only)   │
│  ├── autostart.rs      XDG autostart reconciliation        │
│  ├── window_utils.rs   Compositor-specific focus           │
│  └── types.rs          Shared Rust types                   │
└────────────────────────────────────────────────────────────┘
```

## Thread model

The launcher boots a small number of long-lived background threads / tasks
in addition to the main Tauri UI thread. They communicate with the
frontend via Tauri events and with each other via the shared
`SharedLauncherState` (mutex-guarded). Every loop checks the
`shutdown: Arc<AtomicBool>` stored in `AppState` between iterations so a
clean exit can drain them - `lib.rs` flips that flag during the Tauri
`RunEvent::Exit` handler and gives them a brief window to wind down.

| Thread / task | Lives in | Lifecycle | Owns | Talks back via | Shutdown |
|---|---|---|---|---|---|
| **gilrs controller polling** | `src-tauri/src/controller.rs::spawn_controller_thread` | Forever (one per launcher boot) | The `gilrs::Gilrs` handle and the per-pad rumble effect state. | Emits `controller_input`, `controller_connected`, `controller_disconnected` Tauri events on a 8 ms tick. | Checks `shutdown` between polls and exits the loop. |
| **MQTT eventloop** | `src-tauri/src/mqtt/mod.rs::spawn_mqtt_thread` | Forever, but **conditional** - only spawned if `config.mqtt` is set. | The `rumqttc` async eventloop, reconnect/backoff state (1, 2, 4, …, 60 s cap), and the outbound publish queue. | Mutates `SharedLauncherState` on inbound commands; emits Tauri events for frontend-facing effects (`ActionEffects`); publishes retained state, command acks, and the LWT availability topic. | Checks `shutdown` on each loop turn; the eventloop is dropped, which sends a clean MQTT disconnect. |
| **Foreground enforcement loop** | Closure inside `setup()` in `src-tauri/src/lib.rs` (release builds only) | Forever, but **release-only** - gated by `cfg(not(debug_assertions))` at the call site so dev builds never refocus your editor. | A reference to the shared state plus the compositor-specific focus helpers in `window_utils.rs`. | No frontend traffic - it operates on the OS window directly. | Sleeps 5 s between iterations, checks `shutdown` on every wake. Skips refocus while `gameRunning` is true (the game owns the foreground while it's up). |
| **Auto-updater check** | `src-tauri/src/updater.rs::spawn_auto_check` | **One-shot** Tokio task, only spawned if `updater.enabled: true` and only compiled into release builds. | The Tauri updater handle and the channel-aware endpoint URL. | Emits a Tauri event when an update is found / applied so the frontend can show progress, then exits. | No loop to shut down - the task finishes naturally after the check (or after applying an update, which restarts the process). |

The Tauri UI thread owns everything else: every `#[tauri::command]` runs
on it, the SolidJS frontend talks to it via `invoke` / `emit`, and the
custom URI schemes (`game-asset://`, `app-asset://`) are served from it.

## Data flows

### Startup

```
config/mod.rs    load config.yaml
  ↓
lib.rs           seed AppState (games, categories, ui_config)
  ↓
commands.rs      get_games / get_categories / get_ui_config
  ↓
App.tsx          setData(), setUiConfig()
  ↓
store/           reactive state drives the carousel render
```

### Game launch

```
User presses A / Enter
  ↓
App.tsx                       invoke("launch_game", { id })
  ↓
commands.rs                   launch_game() → game_process.launch(...)
  ↓
game_process/launchers.rs     spawn process, monitor stdout/stderr
  ↓ emit
"game_started"                App.tsx setGameRunning(true)
"game_stopped"                App.tsx setGameRunning(false)
```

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

### MQTT remote control

```
MQTT broker
  ↓ subscribe
mqtt/mod.rs          rumqttc event loop
  ↓
mqtt/actions.rs      handle_message() → dispatch
  ↓
game_process / app_handle.emit / shared state
  ↓
Frontend reacts to emitted Tauri events
```

## State management

The frontend uses SolidJS's built-in reactive store (`createStore` from `solid-js/store`). All state lives in a single `LauncherState` object provided via context from `LauncherStoreProvider` (`src/store/index.tsx`). Components read from `state` and write through `actions`. In development mode every state mutation is logged to the browser console.

Key state fields:

| Field | Type | Purpose |
|---|---|---|
| `view` | `'loading' \| 'main' \| 'settings' \| 'media' \| 'playing' \| 'easter-egg'` | Which top-level view is shown. `playing` is the consolidated in-game view (covers launching / playing / exiting). |
| `games` | `Game[]` | Full game list loaded from config |
| `categories` | `Category[]` | Category list, sorted by `sortOrder` |
| `selectedCategoryId` | `string` | Active category tab |
| `selectedGameIndex` | `number` | Cursor within the filtered game list |
| `gameRunning` | `boolean` | Whether a game process is active |
| `onlyGameId` | `string \| null` | Kiosk single-game restriction. When set, the carousel and category strip are hidden and the slideshow is disabled. |
| `locked` | `boolean` | Input lock (set via MQTT) |
| `launchingGame` | `Game \| null` | Game currently in the pre-launch countdown |
| `launching` | `boolean` | True between countdown completion and `game_started` (drives the launching display inside the playing view) |
| `ingameMenuActive` | `boolean` | Whether the consolidated in-game menu is open inside the playing view |

## Custom URI schemes: `game-asset://` and `app-asset://`

Local assets are served via two custom Tauri URI schemes registered at startup in `lib.rs`. Both resolve under the app data directory and run requests through a canonicalisation step that rejects path-traversal (`..`) and any resolved path that escapes the sandbox.

```
game-asset://games/<game-id>/<filename>
  ↓
~/.config/sidequest-launcher/games/<game-id>/<filename>

app-asset://<filename>
  ↓
~/.config/sidequest-launcher/<filename>
```

`game-asset://` is intended for per-game assets (cover, logo, screenshots). `app-asset://` serves launcher-wide branding from the appdata root (e.g. a notch logo placed next to `config.yaml`).

The handler returns file bytes with the appropriate MIME type, a 403 for traversal attempts, or a 404 if the file does not exist. The frontend falls back to `public/default-cover.png` for missing cover art.

## Key component roles

| Component | Role |
|---|---|
| `App.tsx` | Root: initialises state, wires all Tauri event listeners, dispatches keyboard/controller input |
| `GameCarousel` | Horizontal strip of game covers; category tab bar |
| `CenterPanel` | Game metadata panel: logo, description, developer, country flag, tags, screenshots |
| `MediaOverlay` | Full-screen screenshot browser. Each `screenshotUrls` entry is rendered through a plain `<img>` tag. |
| `IdleOverlay` | Kiosk-style screensaver. Cycles through the launcher's `games` list in randomly-shuffled order and renders a full-screen slide per game (random screenshot with subtle Ken Burns pan, logo or title, developer/publisher credit, release year, country, player count, tags, description excerpt) with a constant bottom label. Any input dismisses it; the dismiss handler reports the on-screen game id back to App.tsx so the carousel can be navigated to that game. Disabled in `only_game` mode. |
| `SettingsMenu` | Modal with Help, About, language/volume controls, and system shutdown/restart |
| `PlayingView` | Consolidated full-screen view for an active game session. Internally chooses between three displays based on a `phase` prop (`launching` / `playing` / `exiting`) and hosts the in-game menu (Settings, Help, About game, optional Restart launcher, Exit game) plus per-game help and about-game subviews. |
| `ExitGameDialog` | Shared modal used both for explicit exit-game confirmation (no countdown) and for the in-game idle "still there?" prompt (with a `countdownSecs` prop). The visual design is identical between the two; only the heading and the optional countdown line change. |
| `LaunchCountdown` | Pre-launch countdown with cancel option |
| `ControlHint` | Reusable on-screen Xbox button icon + label |
| `TopNotch` | Optional branding pill anchored to the top-centre of the screen - image, text, or both. Configured via `ui.notch`. |
| `BottomBar` | Footer with controller count indicator, clock, and control hints |
| `Background` | Animated dual-layer background with crossfade transitions |
| `LockOverlay` | Full-screen overlay shown when the launcher is locked via MQTT |
| `LoadingScreen` | Initial splash shown while the frontend is fetching games, categories, and ui-config |
| `EasterEggOverlay` | Hidden full-screen overlay revealed by a Konami-style sequence - pure flavour |

The `MediaOverlay` and `IdleOverlay` both render screenshots through plain `<img>` tags. `IdleOverlay` adds a Ken Burns pan/zoom and crossfade between slides; `src/lib/media.ts` exposes a thin `classifyMedia` wrapper that today only returns `{ kind: 'image', url }`.
