# Architecture

SideLauncher is a desktop application built with [Tauri](https://tauri.app). The frontend is written in [SolidJS](https://solidjs.com) and the backend is written in Rust.

## High-level overview

```
┌────────────────────────────────────────────────────────────┐
│  Frontend (SolidJS + WebKit)                               │
│  src/                                                      │
│  ├── App.tsx          Root component, event wiring         │
│  ├── store/           Reactive state                       │
│  ├── components/      UI components                        │
│  └── types/           TypeScript types                     │
└──────────────────────┬─────────────────────────────────────┘
                       │ Tauri IPC (invoke / emit)
┌──────────────────────▼─────────────────────────────────────┐
│  Backend (Rust)                                            │
│  src-tauri/src/                                            │
│  ├── commands.rs      IPC command handlers                 │
│  ├── config.rs        Config loading & types               │
│  ├── game_process.rs  Game launching & monitoring          │
│  ├── controller.rs    Gamepad input (gilrs)                │
│  ├── mqtt.rs          MQTT client                          │
│  ├── mqtt_state.rs    Shared launcher state                │
│  ├── window_utils.rs  Compositor-specific focus            │
│  └── types.rs         Shared Rust types                    │
└────────────────────────────────────────────────────────────┘
```

## Data flows

### Startup

```
config.rs        load config.yaml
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
App.tsx          invoke("launch_game", { id })
  ↓
commands.rs      launch_game() → game_process.launch(...)
  ↓
game_process.rs  spawn process, monitor stdout/stderr
  ↓ emit
"game_started"   App.tsx setGameRunning(true)
"game_stopped"   App.tsx setGameRunning(false)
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
mqtt.rs          handle_action()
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

## Custom URI scheme: `game-asset://`

Game images are stored under the app data directory and served via a custom Tauri URI scheme registered at startup in `config.rs`:

```
game-asset://games/<game-id>/<filename>
  ↓
~/.config/sidequest-launcher/games/<game-id>/<filename>
```

The handler returns the file bytes with the appropriate MIME type, or a 404 response if the file does not exist. The launcher falls back to `public/default-cover.png` for missing cover art on the frontend side.

## Key component roles

| Component | Role |
|---|---|
| `App.tsx` | Root: initialises state, wires all Tauri event listeners, dispatches keyboard/controller input |
| `GameCarousel` | Horizontal strip of game covers; category tab bar |
| `CenterPanel` | Game metadata panel: logo, description, developer, country flag, tags, screenshots |
| `MediaOverlay` | Full-screen media browser shown when the user opens a game's trailer / screenshots. Auto-classifies each URL: YouTube links → IFrame embed; `.mp4`/`.webm`/etc. → Video.JS v10 `background-video` web component; everything else → `<img>`. |
| `IdleOverlay` | Kiosk-style screensaver. Cycles through the launcher's `games` list in randomly-shuffled order and renders a full-screen slide per game (random screenshot with subtle Ken Burns pan, logo or title, developer/publisher credit, release year, country, player count, tags, description excerpt) with a constant bottom label. Any input dismisses it; the dismiss handler reports the on-screen game id back to App.tsx so the carousel can be navigated to that game. Disabled in `only_game` mode. |
| `SettingsMenu` | Modal with Help, About, language/volume controls, and system shutdown/restart |
| `PlayingView` | Consolidated full-screen view for an active game session. Internally chooses between three displays based on a `phase` prop (`launching` / `playing` / `exiting`) and hosts the in-game menu (Settings, Help, About game, optional Restart launcher, Exit game) plus per-game help and about-game subviews. |
| `ExitGameDialog` | Shared modal used both for explicit exit-game confirmation (no countdown) and for the in-game idle "still there?" prompt (with a `countdownSecs` prop). The visual design is identical between the two; only the heading and the optional countdown line change. |
| `LaunchCountdown` | Pre-launch countdown with cancel option |
| `ControlHint` | Reusable on-screen Xbox button icon + label |
| `TopNotch` | Optional branding pill anchored to the top-centre of the screen — image, text, or both. Configured via `ui.notch`. |
| `BottomBar` | Footer with controller count indicator, clock, and control hints |
| `Background` | Animated dual-layer background with crossfade transitions |
| `LockOverlay` | Full-screen overlay shown when the launcher is locked via MQTT |
| `LoadingScreen` | Initial splash shown while the frontend is fetching games, categories, and ui-config |
| `EasterEggOverlay` | Hidden full-screen overlay revealed by a Konami-style sequence — pure flavour |

Shared media helpers live in `src/lib/media.ts` (`classifyMedia`, `youtubeEmbedUrl`, `inferVideoMime`, `youtubeThumbnail`) and are used by `MediaOverlay`. `IdleOverlay` is image-only (Ken Burns crossfaded screenshots) and does not use Video.JS or the YouTube IFrame API.
