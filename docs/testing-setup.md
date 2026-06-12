# SideLauncher - testing setup

This document explains how to install the dependencies the test suite needs and how to run each layer (Rust unit + integration, Vitest, WebdriverIO E2E with virtual gamepad). The structure mirrors `docs/TEST_PLAN.md` §11 - the canonical list of what each test ID covers lives there.

The suite is **designed for local execution** on a developer/QA workstation. It is not wired into CI; running the full pipeline takes ~5 minutes plus whatever cargo's first-build penalty costs.

---

## 1. One-time machine setup

You only need to do this once per workstation.

### 1.1 System packages

Pick the right line for your distro. The list is the union of everything the four layers need; if you skip the E2E suite you can skip `webkit2gtk-driver`, `xdotool`, `python-evdev`, etc.

**Arch / Manjaro:**

```bash
sudo pacman -S --needed \
    base-devel \
    webkit2gtk-4.1 \
    python python-evdev \
    xdotool wmctrl \
    grim slurp \
    mosquitto \
    allure
```

> **Arch caveat:** Arch builds `webkit2gtk-4.1` *without* the `WebKitWebDriver`
> binary (`ENABLE_WEBDRIVER=OFF`), and no official package provides it - the
> E2E suite cannot run natively on Arch. Run it from a Debian-based container
> instead (see §1.6) or on a Debian/Ubuntu machine. The unit, integration,
> and frontend suites are unaffected.

On distros that do ship the driver, `wdio.conf.ts` finds it on `$PATH` or in
the usual libexec dirs and passes `--native-driver` to tauri-driver
automatically; `$WEBKIT_WEBDRIVER` overrides the lookup for anything exotic.

**Debian / Ubuntu 24.04+:**

```bash
sudo apt install -y \
    build-essential \
    libwebkit2gtk-4.1-dev webkit2gtk-driver \
    python3 python3-evdev \
    xdotool wmctrl \
    grim slurp \
    mosquitto
```

Allure is not in the Ubuntu repos - install via the standalone tarball or `npm i -g allure-commandline`.

**Fedora 40+:**

```bash
sudo dnf install -y \
    @development-tools \
    webkit2gtk4.1-devel \
    python3-evdev \
    xdotool wmctrl \
    grim slurp \
    mosquitto
```

### 1.2 Rust toolchain

```bash
# Stable toolchain - same one the build uses.
rustup default stable
# tauri-driver - required for the E2E suite.
cargo install tauri-driver --locked
```

`wdio.conf.ts` looks for `tauri-driver` in `$TAURI_DRIVER` (explicit override), then `~/.cargo/bin/tauri-driver` (the `cargo install` default), then `$PATH`, and aborts with a pointer to this document if none resolve.

### 1.3 uinput permissions (E2E only)

The virtual-gamepad daemon creates a `/dev/uinput` device. By default that requires root; the one-time fix is:

```bash
# Add a `uinput` group and put yourself in it.
sudo groupadd uinput 2>/dev/null
sudo usermod -aG uinput "$USER"

# Tell udev to chown /dev/uinput to that group.
echo 'KERNEL=="uinput", GROUP="uinput", MODE="0660", OPTIONS+="static_node=uinput"' \
  | sudo tee /etc/udev/rules.d/99-uinput.rules

sudo udevadm control --reload-rules
sudo udevadm trigger
```

Log out and back in so the new group sticks. Verify with:

```bash
id | grep uinput   # should list "uinput"
ls -l /dev/uinput  # group should be "uinput", mode 0660
```

Most distros already give `/dev/input/event*` readable permissions to the `input` group; if `gilrs` can't see the virtual pad even after the uinput rule, add yourself to `input` too: `sudo usermod -aG input "$USER"`.

### 1.4 Optional: real-launcher binaries

These are only needed if you run the `#[ignore]`d tests in `src-tauri/tests/real_launchers.rs`:

| Launcher | Install | Test fixture |
|---|---|---|
| Steam | `pacman -S steam` (or your distro) + sign in | Install AppId 480 (Spacewar) - free Valve test game |
| Proton | Via Steam: install "Proton - Experimental" | Set `SIDEQUEST_PROTON_TEST_EXE` to any Windows `.exe` |
| PCSX2 | AppImage from <https://pcsx2.net/> + symlink to `pcsx2-qt` on `$PATH` | Set `SIDEQUEST_PCSX2_TEST_ISO` to a dummy `.iso` (the file need not be a real PS2 disc; we only test process spawn, not gameplay) |
| DuckStation | AppImage from <https://www.duckstation.org/> + symlink to `duckstation-qt` on `$PATH` | Set `SIDEQUEST_DUCKSTATION_TEST_ISO` similarly |

### 1.5 Frontend deps

From the repo root:

```bash
bun install
```

This pulls in vitest, @solidjs/testing-library, happy-dom, webdriverio, @wdio/* reporters, and allure. (Same lockfile commit you'd ship in a release.)

The E2E suite has its own `e2e/package.json` with the WebdriverIO-specific deps:

```bash
cd e2e && bun install
```

### 1.6 Run the whole suite in a container (Arch / non-Debian / clean-room)

Arch doesn't package `WebKitWebDriver` (see §1.1), so the supported way to
run the E2E suite there - and the easiest way to run *everything* in a known
environment anywhere - is the containerised runner. It prefers **rootless
podman** and falls back to docker:

```bash
sudo modprobe uinput              # once per boot, or persist via modules-load.d
bun run test:container            # full suite: bun run test:all inside the container
bun run test:container test:e2e   # or any single package.json script
CONTAINER_ENGINE=docker bun run test:container   # force docker
```

What it does (`docker/tests.Dockerfile` + `scripts/test-in-container.sh`):

- Ubuntu 24.04 image with the Debian deps from §1.1 (including
  `webkit2gtk-driver`), rustup, bun, and a baked-in `tauri-driver`.
- The repo is bind-mounted at `/work`; all caches (cargo registry, the
  container's glibc-specific `target/`, bun) live under the gitignored
  `.docker/` in the repo, so runs are incremental, your host
  `src-tauri/target/` is untouched, and nothing ends up root-owned (the
  container runs as your uid - via `--userns=keep-id` on rootless podman).
- The GUI runs under Xvfb inside the container; the E2E virtual gamepad is
  created through the host kernel's `/dev/uinput` and enumerated via the
  host's udev database (`/dev/input` and `/run/udev` are mounted in - this
  is why the runner is Linux-host-only and won't work under Docker Desktop
  or `podman machine` on macOS/Windows).
- The first run compiles the launcher from scratch into `.docker/target`
  (several minutes); later runs are incremental.

The §1.3 uinput permissions apply to the container too (it sees the host's
device nodes). On rootless podman your supplementary groups (`input`,
`uinput`) carry across via `--group-add keep-groups`; on docker / rootful
podman the script passes the host gids and a device-cgroup rule explicitly.

**E2E fixture config:** the E2E suite is hermetic - `wdio.conf.ts` seeds
`e2e/fixtures/config.yaml` (three fixture games, two categories) into a
throwaway XDG dir (`e2e/.e2e-appdata/`) before each session, in the
container and locally alike. Export `E2E_USE_REAL_CONFIG=1` to run the
specs against your own config instead.

**Alternative - distrobox:** if you prefer an interactive container that
shares your display and `$HOME` (the launcher window appears on your real
compositor instead of Xvfb), create an Ubuntu 24.04 distrobox, install the
§1.1 Debian deps + rustup inside it, `cargo install tauri-driver --locked
--root ~/.local/share/sidequest-e2e`, and run with
`TAURI_DRIVER=~/.local/share/sidequest-e2e/bin/tauri-driver` and a dedicated
`CARGO_TARGET_DIR` exported.

---

## 2. Running the suite

All commands below are run from the repo root unless noted otherwise.

### 2.1 Rust unit tests - `bun run test:rust`

```bash
bun run test:rust
```

Equivalent to `cd src-tauri && cargo test --workspace`. Runs every `#[cfg(test)] mod tests` block inside `src-tauri/src/*`. No external dependencies - pure logic only (config parsing, MQTT topic strings, /proc helpers against `FakeProc`, etc.).

Expected runtime: under 30 seconds.

### 2.2 Rust integration tests - `bun run test:rust:integration`

```bash
bun run test:rust:integration
```

Equivalent to `cd src-tauri && cargo test --test '*' -- --test-threads=1`. Runs every file in `src-tauri/tests/`:

- `process_lifecycle.rs` - spawns real `sleep` subprocesses; verifies the `/proc`-walking helpers against them.
- `playtime_persistence.rs` - atomic-write + concurrent-add stress test on `PlaytimeStore` with `TempDir`.
- `config_loading.rs` - full YAML round-trip including tilde expansion and per-section defaults.
- `real_launchers.rs` - `#[ignore]`d by default. Run separately when you've set up the launcher fixtures:

```bash
cd src-tauri && cargo test --test real_launchers -- --ignored --test-threads=1
```

### 2.3 Frontend unit tests - `bun run test:unit`

```bash
bun run test:unit
```

Equivalent to `vitest run`. Uses happy-dom + `@solidjs/testing-library`. Covers:

- `src/lib/markdown.test.ts` - sanitiser (SEC-11/12)
- `src/lib/country.test.ts` - ISO/regional-flag resolution
- `src/lib/media.test.ts` - media classifier
- `src/lib/eventBus.test.ts` - typed pub/sub
- `src/lib/dispatchAction.test.ts` - full input-gating matrix (INPUT-70..77, IDLE-*, RT-*)
- `src/i18n/i18n.test.ts` - locale switching, template variables
- `src/store/store.test.tsx` - every reducer / mutation

Watch mode: `bun run test:unit:watch`. Coverage: `vitest run --coverage`.

Expected runtime: under 5 seconds.

### 2.4 E2E with virtual gamepad - `bun run test:e2e`

This is the most involved layer. The flow:

1. `wdio.conf.ts::onPrepare` runs `cargo build` if `src-tauri/target/debug/sidequest-launcher` is missing.
2. `beforeSession` spawns the python-evdev virtual gamepad daemon (a single `python3` process speaking JSON on stdin/stdout).
3. `beforeSession` then spawns `tauri-driver`, which launches the launcher debug binary under `WebKitWebDriver`.
4. Specs use `pad().press('a')` / `pad().stick('left', 32000, 0)` / etc. to feed inputs and `getFrontendState()` / `getRustState()` to assert.
5. `afterSession` kills both processes; Allure results land in `e2e/allure-results/`.

```bash
bun run test:e2e          # one full run
bun run test:e2e:report   # open the Allure HTML report
```

Run under Xvfb on a CI runner or headless box: prepend `xvfb-run -a`.

If you need to debug a single spec interactively, point WDIO at it directly:

```bash
cd e2e && bunx wdio run wdio.conf.ts --spec test/specs/smoke.e2e.ts
```

### 2.5 Everything in one go - `bun run test:all`

```bash
bun run test:all
```

`test:rust && test:unit && test:e2e`. Stops on the first failure. Roughly 5 minutes including the first cargo build.

---

## 3. Layering and what each layer is for

| Layer | What it catches | What it doesn't |
|---|---|---|
| **Rust unit (`cargo test`)** | Pure-logic bugs in config parsing, mqtt topic composition, /proc walking, playtime persistence, controller axis math, locale validation, MQTT payload extraction, LauncherError JSON shape. | Anything that needs Tauri's IPC runtime, gilrs's real event loop, or a live window. |
| **Rust integration (`tests/`)** | Real `/proc` interaction with spawned processes, real disk I/O round-trips, real binary invocations for the launcher fixtures. | Anything that requires the WebView (Y → Help, in-game menu visibility flags, etc.). |
| **Frontend unit (Vitest)** | SolidJS store mutations, dispatchAction routing, markdown sanitiser, country resolver, i18n template substitution, event bus, hooks. | Anything that requires real DOM layout, WebKit rendering, or Tauri IPC. |
| **E2E (WebdriverIO + uinput)** | Full controller → gilrs → IPC → SolidJS → DOM round-trip. Boot, carousel nav, view switches, settings menu open/close. | Performance, soak (PERF-* and ENV-* cases - covered manually). |

---

## 4. Adding new tests

### Rust unit test

1. Find the module under `src-tauri/src/` that owns the function under test.
2. Add or extend the `#[cfg(test)] mod tests` block at the bottom of that file.
3. Use `serial_test::serial` if your test mutates process-global state (env vars, HOME, etc.).
4. Use `tempfile::TempDir` for filesystem fixtures - never touch the developer's real `~/.config/`.

### Frontend unit test

1. Co-locate with the module under test: `src/lib/foo.ts` → `src/lib/foo.test.ts`.
2. Import from `vitest`, not jest. Use `@solidjs/testing-library`'s `render()` for components.
3. For tests that need the store, mount it via the `LauncherStoreProvider` + Probe pattern in `src/store/store.test.tsx`.

### E2E spec

1. Add a `*.e2e.ts` file under `e2e/test/specs/`.
2. Import `pad` from `../support/pad.js` for inputs and `getFrontendState` / `getRustState` from `../support/state.js` for assertions.
3. Attach screenshots at meaningful points via `allure.addAttachment(name, await browser.takeScreenshot(), 'image/png')`.
4. The pad helper resets between every spec; you don't need to release buttons manually unless your spec depends on intra-spec state.

---

## 5. Troubleshooting

| Symptom | Likely cause | Fix |
|---|---|---|
| `Permission denied: /dev/uinput` | Group/udev rule not applied or you didn't re-login. | Verify with `id | grep uinput`. If missing, log out and back in. |
| Virtual pad created but launcher reports `controllerCount: 0` | Missing capability bits, or gilrs cached an empty list before the device appeared. | Restart the launcher; check `evtest /dev/input/event*` from another terminal to confirm the kernel sees the device. |
| `can not find binary WebKitWebDriver` / `WebKitWebDriver not found` | Binary missing (Arch doesn't package it at all - see §1.1 caveat) or in an unprobed location. | Debian/Ubuntu: install `webkit2gtk-driver`. Arch: use the container setup (§1.6). Unprobed location: set `WEBKIT_WEBDRIVER=/path/to/WebKitWebDriver`. |
| Vitest hangs on `solid-js` import | Vitest didn't pre-bundle solid through `vite-plugin-solid`. | Confirm `vitest.config.ts` includes `plugins: [solid()]` and the `solid-js` entry in `deps.optimizer.web.include`. |
| `cargo test` panics on `expand_tilde` cases | Another test ran in parallel and mutated `HOME`. | The `#[serial]` annotation should prevent this; if you see it, check that `serial_test` is in `[dev-dependencies]`. |
| E2E screenshots are blank | WebKitWebDriver race with paint. | Insert `await browser.pause(150)` between the action and the screenshot. The smoke spec already does this for the post-nav screenshots. |
| `bun run test:e2e` exits with "cargo build failed" | First run, missing system deps. | Run `bun run tauri dev` once manually to surface the real cargo error. |

---

## 6. Release-gate checklist (cross-reference)

Quick map from the §18 release gates in `docs/TEST_PLAN.md` to the test files that cover them:

| Plan area | Where it's covered |
|---|---|
| BOOT-01..BOOT-24 | `src-tauri/src/config/mod.rs` (unit) + `src-tauri/tests/config_loading.rs` |
| LAUNCH-01, LAUNCH-30, LAUNCH-40, LAUNCH-50 | `src-tauri/tests/real_launchers.rs` (`--ignored`) |
| LAUNCH-08 | `src-tauri/src/game_process/mod.rs::tests` (UNIT-R-13b in spirit - guarded against by the early `app_id == 0` check) |
| LAUNCH-77 | `src-tauri/src/playtime.rs::tests` + `src-tauri/tests/playtime_persistence.rs` |
| LAUNCH-78 | Manual - relies on real `wait()` semantics; documented in code |
| MQTT-01, MQTT-20..MQTT-53 | Topic composition in `mqtt/topics.rs::tests`; payload parsing in `mqtt/actions.rs::tests`; full handler matrix needs a live broker (manual) |
| RT-01..RT-26, RT-35 | E2E covers RT-01 (Y → Help); the rest require a real running game and are manual |
| SETT-26..SETT-31 | `src-tauri/src/commands.rs::tests` (UNIT-R-14b for `normalise_locale`) + manual |
| SETT-41..SETT-46 | Manual (no test harness for licenses table rendering yet) |
| SEC-01..SEC-13 | `src-tauri/src/lib.rs::tests` (UNIT-R-04a) + `src/lib/markdown.test.ts` (SEC-11, SEC-12) |
| WIN-01..WIN-04 | `src-tauri/src/window_utils.rs::tests` (env-var detection) + manual on each compositor |
| PERF-01..PERF-03 | Manual - soak/perf testing not automated |
| Static gates (`bun run lint`, `cargo clippy`, etc.) | Pre-commit hook in `.githooks/pre-commit` |
