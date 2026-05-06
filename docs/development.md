# Development Guide

## Prerequisites

| Tool | Version | Install |
|---|---|---|
| Rust (stable) | latest | [rustup.rs](https://rustup.rs) |
| Bun | latest | [bun.sh](https://bun.sh) |
| Tauri CLI | v2 | `cargo install tauri-cli` |
| System libs | — | see below |

> **Note:** The project uses **Bun** as its package manager, not npm or yarn. All frontend commands should use `bun` / `bunx`.

### System libraries (Linux)

**Arch / CachyOS:**
```bash
sudo pacman -S base-devel webkit2gtk-4.1 gst-plugins-base gst-plugins-good \
  gst-plugins-bad gst-libav libpulse
```

**Ubuntu / Debian:**
```bash
sudo apt install build-essential libwebkit2gtk-4.1-dev libssl-dev \
  libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev \
  gstreamer1.0-plugins-base gstreamer1.0-plugins-good \
  gstreamer1.0-plugins-bad gstreamer1.0-libav libpulse-dev
```

**Fedora:**
```bash
sudo dnf install webkit2gtk4.1-devel openssl-devel gtk3-devel \
  libappindicator-gtk3-devel librsvg2-devel gstreamer1-plugins-base-devel \
  gstreamer1-plugins-good gstreamer1-plugins-bad-free gstreamer1-plugin-libav \
  pulseaudio-libs-devel
```

---

## Setup

```bash
git clone https://github.com/Side-Quest-Bar/launcher.git
cd launcher
bun install
```

---

## Dev commands

| Command | Description |
|---|---|
| `bunx tauri dev` | Start a windowed dev build with hot-reload (frontend + backend) |
| `bun run dev` | Start only the Vite dev server (frontend only, no Tauri) |
| `bun run prepare` | Regenerate PandaCSS styled-system (run after editing `panda.config.ts`) |
| `bunx tauri build` | Build the production binary |

The dev build runs windowed with developer tools enabled. The production build runs full-screen with the cursor hidden.

### Environment quirk

Both `tauri` and `tauri:build` scripts in `package.json` set `WEBKIT_DISABLE_DMABUF_RENDERER=1`. This works around a WebKit/Mesa issue on certain Linux driver configurations that causes a blank window. It is set automatically when using `bunx tauri`; you do not need to set it manually.

### Logging

The launcher logs to **both** stderr and a file in the app data directory
(`~/.local/share/sidequest-launcher/sidequest-launcher.log` on Linux). The
logger is `fern` initialised inside `src-tauri/src/logging.rs`.

```bash
# Bump verbosity for one run
bun run tauri dev -- --log-level debug

# Or via env var (also honoured)
RUST_LOG=trace bun run tauri dev

# Override the log file path
bun run tauri dev -- --log-file /tmp/sidequest.log
```

Levels resolve in this order: `--log-level` CLI flag → `SIDELAUNCHER_LOG_LEVEL`
env var → `RUST_LOG` env var → `logging.level` in `config.yaml` → built-in
default (`info`).

---

## Code style

### TypeScript / SolidJS

Formatted and linted with [Biome](https://biomejs.dev):

```bash
bunx biome check --write .      # fix all auto-fixable issues
bunx biome check .              # check only (CI)
```

The config is in `biome.json`. TypeScript is checked in strict mode (`noUnusedLocals`, `noUnusedParameters`). Do not leave unused imports or variables.

### Rust

```bash
cargo fmt                       # format
cargo clippy --all-targets -- -D warnings   # lint (no warnings allowed)
```

---

## Styling

The project uses [PandaCSS](https://panda-css.com) for its design token layer, alongside plain CSS Modules for component-level styles.

- **CSS Modules** (`.module.css`): Each component has a co-located stylesheet imported as `s`. Use these for layout and component-specific styles.
- **PandaCSS**: Used for the global design token system (colours, spacing, etc.). The generated `styled-system/` output is committed and rebuilt by `bun run prepare` when `panda.config.ts` changes.
- **Global styles**: `src/App.css` sets CSS custom properties used across all components (colours, z-indices, animation durations, header/footer heights).

Do not use inline styles. Do not add unused CSS classes.

---

## Debugging

### Frontend

The dev build opens with developer tools. All state mutations are logged to the console in dev mode — look for `[Store]` groups.

### Backend

Set `RUST_LOG` before running:

```bash
RUST_LOG=debug bunx tauri dev     # verbose
RUST_LOG=info bunx tauri dev      # quieter
```

Game process stdout/stderr is emitted as `game_log` Tauri events and also written to the terminal.

### VSCode — Rust breakpoints

The repo includes a ready-made VSCode debug configuration. To use it:

1. Install the **CodeLLDB** extension (`vadimcn.vscode-lldb`) — it is listed in `.vscode/extensions.json` so VSCode will prompt you on first open.
2. Press **F5** (or open the Run & Debug panel and select **Tauri Dev (debug Rust)**).

What happens under the hood:

- VSCode starts the Vite dev server in the background (via the `ui-dev-server` task in `.vscode/tasks.json`) and waits for it to report a local URL.
- CodeLLDB then compiles the Rust backend in debug mode and launches the binary, attaching the debugger automatically.
- `WEBKIT_DISABLE_DMABUF_RENDERER=1` is set for you, matching the behaviour of `bunx tauri dev`.

Once the app is running you can set breakpoints in any `.rs` file in `src-tauri/src/` and they will be hit normally. Variable inspection, call stacks, and step-through all work via the LLDB debugger. The frontend WebView still has its own developer tools accessible from the Tauri window as usual.

---

## Testing with a local config

1. Create the config directory:
   ```bash
   mkdir -p ~/.config/sidequest-launcher
   ```
2. Copy the example config:
   ```bash
   cp config.yaml.example ~/.config/sidequest-launcher/config.yaml
   ```
3. Edit it to point at real game files and binaries.
4. Run `bunx tauri dev` — the dev build picks up the config automatically.

In dev mode the launcher also checks for a `config.yaml` in the current working directory first, so you can keep a test config in the repo root without touching your production config (it is in `.gitignore`).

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
│   │   ├── config.rs           # Config loading and game-asset:// URI handler
│   │   ├── controller.rs       # Gamepad polling (gilrs)
│   │   ├── game_process.rs     # Game launch, monitor, stop
│   │   ├── mqtt.rs             # MQTT client
│   │   ├── mqtt_state.rs       # Shared launcher status (Idle/Menu/Playing)
│   │   ├── window_utils.rs     # Compositor-specific window focus
│   │   ├── types.rs            # Rust type definitions and Tauri event payloads
│   │   └── lib.rs              # App setup, state init, thread spawning
│   ├── about.md                # In-app About page content (bundled at compile time)
│   ├── help.md                 # Default in-app Help page (copied to config dir on first run)
│   └── tauri.conf.json         # Tauri app configuration
├── docs/                       # Developer documentation
├── config.yaml.example         # Example configuration
├── panda.config.ts             # PandaCSS design token configuration
├── biome.json                  # Biome linter configuration
└── CLAUDE.md                   # AI assistant instructions
```

---

## Common tasks

### Add a new game launcher type

1. Add a new variant to `LauncherConfig` in `src-tauri/src/types.rs`.
2. Add the launch logic branch in `GameProcessManager::launch()` in `game_process.rs`.
3. Add a serde-deserializable config struct in `config.rs` if the type needs global config.
4. Update the `Launcher` type in `src/types/index.ts` to match.
5. Update `config.yaml.example` with an example entry.
6. Update `docs/game-launchers.md` with the new type's field reference.

### Add a new Tauri command

1. Write the handler in `commands.rs` with `#[tauri::command]`.
2. Register it in the `tauri::Builder::invoke_handler` call in `lib.rs`.
3. Call it from the frontend with `invoke("command_name", { ...args })`.

### Add a new controller button mapping

Edit the `map_button()` function at the bottom of `controller.rs`. The returned string becomes the `action` field in the `controller_input` Tauri event. Handle the new action in `App.tsx`'s controller input handler.

### Change UI colours or spacing

Edit the CSS custom properties in `src/App.css`. The primary accent colour is `--accent` (`#eb5e41`). Font sizes use `clamp()` for TV scaling.
