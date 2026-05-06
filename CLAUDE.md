# CLAUDE.md — SideLauncher

Developer instructions for working with this codebase.

---

## Project overview

SideLauncher is a full-screen game launcher for arcade cabinets and kiosk setups. It is a **Tauri** desktop application: the frontend is **SolidJS** (not React) compiled to a WebView, and the backend is **Rust**.

- Version: 0.1.0 (pre-release)
- Package manager: **Bun** (not npm or yarn — do not use `npm install`)
- Lint/format: **Biome** (TypeScript), **cargo fmt + clippy** (Rust)

---

## Quick start

```bash
bun install                   # install frontend deps
bun run tauri dev             # dev build: windowed, hot-reload, devtools open
bun run tauri:build           # production build: full-screen, cursor hidden
```

Format and lint:
```bash
bun run lint               # show TypeScript/SolidJS issues
bun run lint:fix           # fix TypeScript/SolidJS issues
cargo fmt                  # format Rust
cargo clippy --all-targets -- -D warnings  # lint Rust (no warnings)
```

---

## Tech stack

| Layer | Technology |
|---|---|
| Frontend framework | SolidJS (reactive signals, not React/hooks) |
| Frontend build | Vite + vite-plugin-solid |
| Styling | CSS Modules + PandaCSS design tokens |
| Desktop shell | Tauri 2 |
| Rust async | Tauri's built-in async runtime |
| Gamepad input | gilrs |
| MQTT | rumqttc |
| Config | serde_yaml |
| Linter (TS) | Biome |
| Package manager | Bun |

---

## Key file locations

### Frontend (`src/`)

| File / dir | Purpose |
|---|---|
| `src/App.tsx` | Root component: Tauri event listeners, keyboard/controller input dispatch, app init |
| `src/store/index.tsx` | Single reactive state store (`LauncherState`); all UI state lives here |
| `src/types/index.ts` | TypeScript types (mirrors Rust types in `src-tauri/src/types.rs`) |
| `src/components/` | One component + one CSS Module per file |
| `src/lib/media.ts` | Shared media URL classification (YouTube vs video file vs image), Video.JS embed helpers, YouTube embed-URL builder. Used by `MediaOverlay` (the in-launcher trailer/screenshot viewer). The idle slideshow is image-only and does not use these helpers. |
| `src/settingsEvents.ts` | Custom event dispatcher for the settings menu input routing |
| `src/App.css` | CSS custom properties: colours, z-indices, heights, transitions |

### Backend (`src-tauri/src/`)

| File | Purpose |
|---|---|
| `lib.rs` | App setup, `AppState` init, thread spawning |
| `commands.rs` | All `#[tauri::command]` handlers (called from frontend via `invoke()`) |
| `config.rs` | Load `config.yaml`, `game-asset://` URI scheme handler |
| `logging.rs` | CLI parsing (`--log-level`, `--log-file`) and dual stderr/file logger setup via `fern` |
| `types.rs` | Rust structs and Tauri event payload types |
| `game_process.rs` | Game launch, stdout/stderr capture, process monitoring, stop/pause/resume |
| `controller.rs` | gilrs gamepad polling loop (8ms), button/axis mapping, event emit |
| `mqtt.rs` | MQTT client, action handler, state publish |
| `mqtt_state.rs` | `SharedLauncherState` — cross-thread state for MQTT and controller |
| `window_utils.rs` | Compositor-specific window focus (Hyprland, Sway, KDE, X11) |

### Config / docs

| File | Purpose |
|---|---|
| `config.yaml.example` | Canonical example of every config option — keep in sync with code |
| `src-tauri/help.md` | Default in-app help page (copied to config dir on first run) |
| `docs/` | Developer documentation (architecture, config, launchers, MQTT, etc.) |

---

## Coding conventions

- **SolidJS, not React**: use `createSignal`, `createMemo`, `createEffect`, `Show`, `For`. Do not use `useState`, `useEffect`, or JSX fragments (`<>`).
- **No unused imports**: TypeScript strict mode enforces `noUnusedLocals` and `noUnusedParameters`. Biome will flag unused imports.
- **CSS Modules**: all component styles go in a co-located `.module.css` file. No inline styles. No unused CSS classes.
- **State mutations**: use `setState` / `produce` from the store — never mutate `state` directly.
- **Rust error handling**: commands return `Result<T, String>`. Use `.map_err(|e| e.to_string())?` for propagation.
- **No comments explaining what the code does**: only add a comment when the *why* is non-obvious.
- **i18n**: every user-facing string must live in `src/i18n/en.ts` (and matching keys added to `de.ts` and `fr.ts`). Import `t` or `tDynamic` from `../i18n` — never hardcode UI text in components. Template variables use `{{ placeholder }}` syntax (e.g. `"Launching {{ title }}…"`). Run `bun run scripts/generate-i18n-countries.ts` after adding a new country code.

---

## Update checklist

When making any change, check whether the following also need updating:

- **`README.md`** — update if you add, remove, or significantly change a user-facing feature (controls, MQTT actions, system requirements, etc.)
- **`config.yaml.example`** — update if you add, rename, or remove any configuration field. Every option must be represented with a comment explaining it.
- **`docs/`** — update the relevant doc file if you change architecture, backend behaviour, a launcher type, MQTT protocol, or the window management approach.
- **`package.json`, `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json`** — bump the version number in all three on releases (CI's `release` workflow verifies they match).
- **`src/types/index.ts`** — keep in sync with `src-tauri/src/types.rs` when changing shared types.

---

## Known quirks

- **`WEBKIT_DISABLE_DMABUF_RENDERER=1`** — set automatically by the npm/bun scripts. Required on some Mesa/WebKit combinations to avoid a blank window.
- **Guide button (Xbox logo)** — only reported by the kernel if `xpadneo` is installed. `Button::Start` (≡ Menu) is the reliable fallback and is mapped to the same `"home"` action.
- **KDE Plasma FSP** — Focus Stealing Prevention must be set to None or Low for the in-game menu to work. See [docs/window-management.md](docs/window-management.md).
- **Bun, not npm** — running `npm install` in this repo will work (Bun is npm-compatible) but `bun install` is faster and produces a `bun.lock` file. Always commit `bun.lock`.
- **PandaCSS codegen** — `styled-system/` is generated, gitignored, and regenerated automatically by Bun's `prepare` lifecycle script (i.e. on every `bun install`). Run `bun run prepare` manually after editing `panda.config.ts`.
- **Dev config lookup** — in debug builds, the launcher checks for `./config.yaml` in the working directory before the standard `~/.config/sidequest-launcher/config.yaml`. Keep a `config.yaml` in the repo root for local testing (it is gitignored).
