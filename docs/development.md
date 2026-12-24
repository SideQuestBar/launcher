# Development Guide

## Prerequisites

| Tool | Version | Install |
|---|---|---|
| Rust (stable) | latest | [rustup.rs](https://rustup.rs) |
| Bun | latest | [bun.com](https://bun.com) |
| System libs | - | see below |

> **Note:** The project uses **Bun** as its package manager, not npm or yarn. All frontend commands should use `bun` / `bunx`.
>
> The Tauri CLI is provided by the `@tauri-apps/cli` devDependency, installed automatically by `bun install` and used by all `bun run tauri*` scripts - there is no need to `cargo install tauri-cli`.

### System libraries (Linux)

**Arch / CachyOS:**
```bash
sudo pacman -S base-devel webkit2gtk-4.1 libpulse
```

**Ubuntu / Debian:**
```bash
sudo apt install build-essential libwebkit2gtk-4.1-dev libssl-dev \
  libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev libpulse-dev
```

**Fedora:**
```bash
sudo dnf install webkit2gtk4.1-devel openssl-devel gtk3-devel \
  libappindicator-gtk3-devel librsvg2-devel pulseaudio-libs-devel
```

---

## Setup

```bash
git clone https://github.com/SideQuestBar/launcher.git
cd launcher
bun install
```

### Pre-commit hook (optional but recommended)

A `.githooks/pre-commit` script runs the same lint + typecheck + clippy
gates that CI runs, but only on the files you've staged. Enable it per
clone:

```bash
git config core.hooksPath .githooks
```

Bypass once for WIP commits with `git commit --no-verify`.

---

## Dev commands

| Command | Description |
|---|---|
| `bun tauri dev` | Start a windowed dev build with hot-reload (frontend + backend) |
| `bun run dev` | Start only the Vite dev server (frontend only, no Tauri) |
| `bun run prepare` | Regenerate `src-tauri/licenses.json` (auto-runs after `bun install`) |
| `bun run lint` | Lint TypeScript / SolidJS (Biome, no fixes) |
| `bun run lint:fix` | Lint and auto-fix with Biome |
| `bun run typecheck` | TypeScript type-check of the frontend and `cli` (`bun check`) |
| `bun run test:unit` | Run the Vitest suite (frontend) |
| `bun run test:cli` | Run the `bun:test` suite of the side-launcher-cli CLI |
| `bun run test:coverage` | Run tests with coverage |
| `bun run i18n:check` | Key + placeholder parity across `src/i18n/locales/*.json` (`@lingual/i18n-check`) |
| `bun run cli <command>` | Run the package CLI from source |
| `bun run cli:build` | Compile side-launcher-cli binaries into `cli/dist/` |
| `bun run licenses` | Regenerate `src-tauri/licenses.json` |
| `bun run clean` | Remove `dist/`, `src-tauri/target/` |
| `bun run tauri:build` | Build the production binary (signs the updater artifact - needs `TAURI_SIGNING_PRIVATE_KEY` + its password in the env) |
| `bun run tauri:build:unsigned` | Build a plain AppImage with no updater artifact and no signing requirement - handy for local smoke-testing a release-flavoured build |

The dev build runs windowed with developer tools enabled. The production build runs full-screen with the cursor hidden.

### Unsigned local builds

`tauri:build:unsigned` overrides `bundle.createUpdaterArtifacts` to `false` via the Tauri CLI's inline `--config` JSON merge, so the bundler skips the `.AppImage.tar.gz` + `.sig` step that normally requires `TAURI_SIGNING_PRIVATE_KEY`. You get a working `src-tauri/target/release/bundle/appimage/SideLauncher_<version>_amd64.AppImage` without setting up signing.

A local AppImage built this way will still **try** to auto-check for updates on launch if your `config.yaml` has `updater.enabled: true` - the binary doesn't know it wasn't signed. For pure local testing, set `updater.enabled: false` (or omit the `updater` section entirely) before running.

### Rendering quirk

The launcher's animations rely on WebKitGTK's GPU (DMA-BUF) renderer. Do not set `WEBKIT_DISABLE_DMABUF_RENDERER=1` out of habit: on current WebKitGTK it switches the whole page to CPU rendering and compositing, and the carousel drops to roughly 10 fps. If a driver leaves the window blank, set `ui.softwareRendering: true` in `config.yaml` for that machine (the launcher then sets the variable itself); `webkit://gpu` in a WebKitGTK browser shows which renderer is in use.

### Logging

The launcher logs to **both** stderr and a file in the app data directory
(`~/.local/share/bar.side-quest.launcher/sidequest-launcher-<timestamp>.log` on Linux). The
logging pipeline is `tauri-plugin-log`, configured inside
`src-tauri/src/logging.rs`. The same pipeline carries both Rust
(`log::info!()`) and SolidJS (`log.info()`) log lines - frontend entries
are tagged with `webview` in the `target` field. Use the frontend wrapper
in `src/lib/log.ts` (`log.info()`, `log.warn()`, `logError(prefix, err)`)
rather than `console.*` so the entries also reach the file.

```bash
# Bump verbosity for one run (the first `--` ends tauri's own arguments, the second cargo's)
bun run tauri dev -- -- --log-level debug

# Or via env var (also honoured)
RUST_LOG=trace bun run tauri dev

# Override the log file path
bun run tauri dev -- -- --log-file /tmp/sidequest.log

# Load another config file (games are read from games/ next to it)
bun run tauri dev -- -- --config /tmp/station/config.yaml
```

Levels resolve in this order: `--log-level` CLI flag → `SIDELAUNCHER_LOG_LEVEL`
env var → `RUST_LOG` env var → `logging.level` in `config.yaml` → built-in
default (`info`). Every source must be a bare level; the env-filter form
(`RUST_LOG=info,hyper=warn`) is not understood and is skipped with a warning
instead of overriding your configured level.

---

## Code style

### TypeScript / SolidJS

Formatted and linted with [Biome](https://biomejs.dev):

```bash
bun run lint:fix      # fix all auto-fixable issues
bun run lint          # check only (CI)
```

The config is in `biome.json`. TypeScript is checked in strict mode (`noUnusedLocals`, `noUnusedParameters`). Do not leave unused imports or variables.

### Rust

```bash
cargo fmt                       # format
cargo clippy --all-targets -- -D warnings   # lint (no warnings allowed)
```

---

## Styling

The project uses plain CSS Modules for component-level styles.

- **CSS Modules** (`.module.css`): Each component has a co-located stylesheet imported as `s`. Use these for layout and component-specific styles.
- **Global styles**: `src/App.css` sets CSS custom properties used across all components (colours, z-indices, animation durations, header/footer heights).

Do not use inline styles. Do not add unused CSS classes.

---

## Debugging

### Frontend

The dev build opens with developer tools. All state mutations are logged to the console in dev mode - look for `[Store]` groups.

### Backend

Set `RUST_LOG` before running:

```bash
RUST_LOG=debug bun tauri dev     # verbose
RUST_LOG=info bun tauri dev      # quieter
```

Game process stdout/stderr is written to the shared log pipeline (terminal + log file).

### VSCode - Rust breakpoints

The repo includes a ready-made VSCode debug configuration. To use it:

1. Install the **CodeLLDB** extension (`vadimcn.vscode-lldb`) - it is listed in `.vscode/extensions.json` so VSCode will prompt you on first open.
2. Press **F5** (or open the Run & Debug panel and select **Tauri Dev (debug Rust)**).

What happens under the hood:

- VSCode starts the Vite dev server in the background (via the `ui-dev-server` task in `.vscode/tasks.json`) and waits for it to report a local URL.
- CodeLLDB then compiles the Rust backend in debug mode and launches the binary, attaching the debugger automatically.

Once the app is running you can set breakpoints in any `.rs` file in `src-tauri/src/` and they will be hit normally. Variable inspection, call stacks, and step-through all work via the LLDB debugger. The frontend WebView still has its own developer tools accessible from the Tauri window as usual.

---

## Testing with a local config

1. Create the config directory:
   ```bash
   mkdir -p ~/.local/share/bar.side-quest.launcher
   ```
2. Copy the example config:
   ```bash
   cp config.yaml.example ~/.local/share/bar.side-quest.launcher/config.yaml
   ```
3. Edit it to point at real game files and binaries.
4. Run `bun tauri dev` - the dev build picks up the config automatically.

In dev mode the launcher first looks for a `config.yaml` in the project root (its working directory, or the parent of `src-tauri/`, where `tauri dev` starts it), so you can keep a test config in the repo root without touching your production config (it is in `.gitignore`). This applies to the early-boot settings too - `logging.*` and `autostart.args` are read before the window exists, and that peek follows the same order, so a repo-root config drives the whole launcher and never mixes with a stale appdata copy.

---

## Project layout

```
sidequest-launcher/
├── src/                        # SolidJS frontend
│   ├── App.tsx                 # Root component: event wiring, keyboard handling
│   ├── store/index.tsx         # Reactive state store
│   ├── components/             # UI components + CSS Modules
│   ├── types/index.ts          # TypeScript type definitions
│   └── settingsEvents.ts       # Settings input event dispatcher
├── src-tauri/
│   ├── src/
│   │   ├── commands.rs         # Tauri IPC commands (called from frontend)
│   │   ├── config/
│   │   │   ├── mod.rs          # Config loader, ensure_config, early-boot peeks
│   │   │   └── types.rs        # Serde structs (LauncherConfig, RunnersConfig, …)
│   │   ├── controller.rs       # Gamepad polling (gilrs)
│   │   ├── game_process/
│   │   │   ├── mod.rs          # GameProcessManager (start/stop/pause/resume)
│   │   │   └── launchers.rs    # Per-variant launch routines (Steam, Proton, …)
│   │   ├── mqtt/
│   │   │   ├── mod.rs          # Client setup + reconnect loop
│   │   │   ├── actions.rs      # Inbound action handlers
│   │   │   ├── discovery.rs    # Home Assistant discovery payload builder
│   │   │   ├── state.rs        # Outbound launcher-state publisher
│   │   │   └── topics.rs       # Topic-string builder
│   │   ├── mqtt_state.rs       # Shared cross-thread launcher state (see LauncherStatus)
│   │   ├── remote/             # Opt-in SideQuest remote management (documented with the web platform)
│   │   │   ├── mod.rs          # boot(), Remote thread, status, launcher hooks
│   │   │   ├── client.rs       # Station-protocol HTTP client (reqwest, blocking)
│   │   │   ├── sync.rs         # Stage + verify a deployment, write staged.json
│   │   │   ├── apply.rs        # Boot-time journaled swap into games/
│   │   │   ├── sessions.rs     # Session tracker + JSONL outbox
│   │   │   └── model.rs        # Wire/on-disk types, path sanitising
│   │   ├── window_utils.rs     # Compositor-specific window focus
│   │   ├── audio.rs            # Default-sink volume via pactl
│   │   ├── util.rs             # lock_or_recover + kill(2) signal helpers
│   │   ├── types.rs            # Rust type definitions and Tauri event payloads
│   │   └── lib.rs              # App setup, state init, thread spawning
│   ├── help.md                 # Default in-app Help page (copied to config dir on first run)
│   └── tauri.conf.json         # Tauri app configuration
├── docs/                       # Developer documentation
├── config.yaml.example         # Example configuration
├── biome.json                  # Biome linter configuration
└── CLAUDE.md                   # AI assistant instructions
```

---

## Common tasks

### Add a new game launcher type

1. Add a new variant to the `Launcher` enum in `src-tauri/src/types.rs`.
2. Add the launch logic branch in `GameProcessManager::launch()` in `src-tauri/src/game_process/mod.rs` and the per-variant routine in `src-tauri/src/game_process/launchers.rs`.
3. Add a serde-deserializable config struct in `src-tauri/src/config/types.rs` if the type needs global config.
4. Update the `Launcher` type in `src/types/index.ts` to match.
5. Update `config.yaml.example` with an example entry.
6. Update `docs/game-launchers.md` with the new type's field reference.

### Add a new Tauri command

1. Write the handler in `commands.rs` with `#[tauri::command]`.
2. Register it in the `tauri::Builder::invoke_handler` call in `lib.rs`.
3. Call it from the frontend with `invoke("command_name", { ...args })`.

### Add a new controller button mapping

Edit the `map_button()` function at the bottom of `controller.rs`. The returned string becomes the `action` field in the `controller_input` Tauri event. Then handle the new action in `src/lib/dispatchAction.ts` - the central router that routes controller events into the right view / modal handler.

### Change UI colours or spacing

Edit the CSS custom properties in `src/App.css`. The primary accent colour is `--accent` (`#eb5e41`). Font sizes use `clamp()` for TV scaling.

---

## Helper scripts and tools

### `side-launcher-cli` (game packages)

The package tooling is a standalone CLI in `cli/` - `new`, `steam`, `itch`,
`check`, `pack` and `install` - built for the studios that hand us packages
as much as for operators. It is documented in
[cli/README.md](../cli/README.md). From the repository:

```bash
bun run cli check games/        # run from source
bun run test:cli                # its bun:test suite
bun run cli:build               # Linux + Windows binaries into cli/dist/
```

The validator (`cli/src/lib/package.ts`) mirrors
`src-tauri/src/games.rs`; when the package format changes, update both and
[game-packages.md](game-packages.md). The release workflow attaches the
compiled binaries to every GitHub release.

### `bun run i18n:check`

Runs [`@lingual/i18n-check`](https://github.com/lingualdev/i18n-check) over
`src/i18n/locales/{en,de,fr}.json` in i18next mode: every key in `en.json`
must exist in the other locales and every translation must use the same
`{{ placeholder }}` variables as the English source. CI fails on drift.
Keys whose English text starts with a literal `<` are listed with `-i` in
the `package.json` script because the i18next parser reads them as tags.

Country names live in `src/i18n/countries-{en,de,fr}.ts`; add a new code to
all three tables by hand (`Intl.DisplayNames` gives you the names).

### `bun run licenses`

Regenerates `src-tauri/licenses.json` by following the `dependencies` of
`package.json` through `node_modules/` for JS deps (it fails if one isn't
installed) and running `cargo metadata` for Rust crates. The JSON ships with
the binary (via `include_str!`) and is rendered into a structured table at
runtime so column headers can be localised.

It runs automatically in two places:

- **After `bun install`** via the `prepare` lifecycle script - fresh
  clones get a complete `licenses.json` without a manual step.
- **Before `bun run tauri:build`** (and `tauri:build:unsigned`) - release
  builds always pick up the latest dependency tree.

The file is gitignored. If cargo isn't installed (frontend-only
contributor), the script logs a warning and emits an empty `rust` array
so `prepare` still succeeds; the Rust build path will fail later for
unrelated reasons anyway.
