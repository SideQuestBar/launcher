# SideLauncher 0.1.0 Pre-Release Refactor Plan

A prioritized, batched refactor proposal compiled from a top-to-bottom audit of
the codebase, targeting pre-release polish and testability prep for the
upcoming test-suite work (see `docs/testing.md`, `docs/TEST_PLAN.md`).

The author has explicitly authorized breaking changes — config keys, MQTT
shapes, command signatures, etc. — in service of a clean codebase. Each batch
below is independently reviewable and leaves the project compiling and
runnable.

---

## Executive summary

Overall, the codebase is in better shape than its file sizes suggest. The Rust
side is cleanly typed, error handling is defensive, logging is consistent, and
config parsing is well-factored. The frontend has good i18n coverage, no
hardcoded user-facing strings, and properly cleans up its effect subscriptions.

The areas that most warrant attention before 0.1.0:

1. **Three god files** — `App.tsx` (1254 lines), `mqtt.rs` (803), `game_process.rs` (741). Each mixes responsibilities and resists testing.
2. **Testability seams that the test plan needs** — `ProcSource` trait, `ActionEffects` trait, free-function `dispatchAction`. None of these exist yet; without them, large parts of `TEST_PLAN.md` waves 1–3 cannot land.
3. **Doc/code drift on a handful of items** — `src-tauri/about.md` is referenced but missing; `styled-system/` is gitignored but docs say it's committed; one README line uses `bun run tauri dev` instead of `bunx tauri dev`.
4. **Pattern duplication** — four micro-event-bus files (`mediaEvents.ts`, `panelEvents.ts`, `playingViewEvents.ts`, `settingsEvents.ts`) implement the same `window.dispatchEvent(new CustomEvent(...))` shape.
5. **Dead code** — `ScreenshotCarousel` is no longer imported anywhere; safe to delete.
6. **Pre-release polish missing** — `bun test`/`typecheck`/`clean` scripts, `tempfile`/`serial_test` dev-deps, GPLv3 SPDX headers, Linux-only `cfg` guards.

None of the issues are blockers; the refactor is incremental and ordered so the
next task (writing tests) benefits maximally from the early batches.

---

## Severity-ranked findings

### Must fix before 0.1.0

| # | Finding | Where |
|---|---|---|
| MUST-1 | `src-tauri/about.md` is missing but referenced in `CLAUDE.md` and `docs/architecture.md` as bundled-at-compile-time. About content is hardcoded inside `SettingsMenu.tsx` (`"Rafael Keramidas"`, `"SideQuest Bar"`, `"Budapest"`). | `CLAUDE.md`, `docs/architecture.md`, `src/components/SettingsMenu.tsx:622` |
| MUST-2 | `styled-system/` is in `.gitignore` (line 5) but `docs/development.md:115` says "the generated `styled-system/` output is committed." One of them is wrong. | `.gitignore:4-5`, `docs/development.md:115` |
| MUST-3 | `README.md:199` uses `bun run tauri dev`; correct invocation is `bunx tauri dev` (this script exists as `tauri` and `bun run tauri dev` does work but is inconsistent with the rest of the file). | `README.md:199` |
| MUST-4 | `src-tauri/Cargo.toml` is missing `tempfile`, `serial_test` dev-dependencies that `TEST_PLAN.md` waves 1–2 require. | `src-tauri/Cargo.toml` |
| MUST-5 | `package.json` lacks `test`, `test:coverage`, `typecheck`, `clean`, `i18n:countries` scripts. CI's `test-frontend` job has a `continue-on-error: true` TODO blocked on this. | `package.json:6-16`, `.github/workflows/ci.yml:81,116` |
| MUST-6 | `ScreenshotCarousel.tsx` is dead code (no imports). Delete. | `src/components/ScreenshotCarousel.tsx` |

### Should fix (high value, low risk)

| # | Finding | Where |
|---|---|---|
| SHOULD-1 | Extract `dispatchAction(action, source, state, actions, ctx, callbacks)` as a free function. `TEST_PLAN.md` Wave 3 specifically calls for this; without it, the dispatch tests can't be written. | `src/App.tsx:326–589` |
| SHOULD-2 | Extract a `ProcSource` trait owning `find_children`, `find_process_by_cmdline`, `find_processes_by_cmdline`, `all_descendants`. Currently duplicated across `game_process.rs` and `window_utils.rs`, and untestable without a real `/proc`. | `src-tauri/src/game_process.rs:669-741`, `src-tauri/src/window_utils.rs:282-315` |
| SHOULD-3 | Extract an `ActionEffects` trait covering `restart`, `reboot`, `shutdown`, `restart_launcher`. `mqtt::handle_action` currently shells out to `systemctl` and calls `app_handle.restart()` inline; trait makes it testable. | `src-tauri/src/mqtt.rs:142-323` |
| SHOULD-4 | Consolidate the four `*Events.ts` files into one `eventBus.ts` with a generic typed dispatcher. The current pattern is identical except for the event name. | `src/mediaEvents.ts`, `src/panelEvents.ts`, `src/playingViewEvents.ts`, `src/settingsEvents.ts` |
| SHOULD-5 | `mqtt.rs` (803 lines) splits naturally into `mqtt/{mod,client,state_payload,actions,discovery}.rs`. State payload, action handler, and HA discovery are already independent. | `src-tauri/src/mqtt.rs` |
| SHOULD-6 | `game_process.rs` (741 lines) splits into `game_process/{mod,launchers,proc,signal,monitor}.rs`. The five launcher-type branches are independent. | `src-tauri/src/game_process.rs` |
| SHOULD-7 | `App.tsx` (1254 lines) — extract `useGameLifecycle()`, `useLockListener()`, `useOnlyGameListener()` hooks for the Tauri event listeners; extract idle slideshow + in-game idle prompt orchestration into `useIdleController()`; move slideshow advance timer entirely into `IdleOverlay`. | `src/App.tsx:691-940` |
| SHOULD-8 | Linux-only modules (`game_process.rs`, `window_utils.rs`, parts of `commands.rs`) have no `#[cfg(target_os = "linux")]` guards. README claims Linux-only but compilation on macOS/Windows would fail at runtime, not compile-time. | several |
| SHOULD-9 | Threads spawned in `lib.rs` (controller, mqtt) are never joined and have no graceful shutdown path. Fine for kiosk use today, but worth a `Drop` impl that cancels them. | `src-tauri/src/lib.rs:162-178` |

### Nice to have

| # | Finding | Where |
|---|---|---|
| NICE-1 | Magic numbers should become named constants (idle tick `2000ms`, force-close `30_000ms`, scroll `120px`, dialog countdown `200ms`). | `src/App.tsx:854,989`, `src/components/ExitGameDialog.tsx:98`, `src/components/SettingsMenu.tsx:238` |
| NICE-2 | Shared CSS patterns (modal backdrop, focused-button background, fadeIn keyframes) appear in 4–5 module files. Extract into `src/App.css` custom properties or a Panda recipe. | various `*.module.css` |
| NICE-3 | `biome.json` is minimal — no `formatter.lineWidth`, no opinionated extra rules. | `biome.json` |
| NICE-4 | No pre-commit hook (Husky/Lefthook). | — |
| NICE-5 | GPLv3 best practice is per-file SPDX headers (`// SPDX-License-Identifier: GPL-3.0-or-later`). Currently absent. | all source files |
| NICE-6 | `LauncherState.ingameMenuActive` is set in App.tsx and read in PlayingView only; arguably a local signal, not store state. Worth re-evaluating during the App.tsx breakdown. | `src/store/index.tsx:20`, `src/App.tsx`, `src/components/PlayingView.tsx` |
| NICE-7 | `tauri.conf.json` `csp: null` should be set (string CSP) before public release; not a blocker for kiosk use. | `src-tauri/tauri.conf.json:25` |
| NICE-8 | `scripts/add-steam-game.ts` and `scripts/generate-i18n-countries.ts` are usable but undocumented in `docs/development.md`. | `docs/development.md` |

---

## Refactor batches

Each batch is sized to be reviewed in one sitting. After every batch the
project compiles, lints, and runs. Batches are ordered so that the testability
batches (B, C) land before the modularization batches (D, E) — this lets the
test suite land on top of clean seams without churning the test code through
later refactors.

### Batch A — Doc/config drift, dead code, release prep (zero-risk)

**Why first:** entirely additive or deletive, no behaviour change, minutes not
hours, and clears the runway for later batches.

**Changes:**
- Create `src-tauri/about.md` with the launcher's About content; have `commands.rs` add a `get_about_content` command parallel to `get_help_content`/`get_licenses_content`. Replace the hardcoded About strings in `SettingsMenu.tsx` with markdown rendering.
- Decide and reconcile `styled-system/` policy — either remove it from `.gitignore` and commit the generated output, or update `docs/development.md:115` to say "regenerated by `bun run prepare`". Recommendation: remove from `.gitignore` and commit (matches the docs and avoids a `prepare` step in CI).
- Fix `README.md:199` to `bunx tauri dev`.
- Delete `src/components/ScreenshotCarousel.tsx` and its CSS module.
- Add `package.json` scripts: `test`, `test:coverage`, `typecheck`, `clean`, `i18n:countries`, `format` (alias of `lint:fix`). Wire them so existing CI behaviour doesn't break.
- Add `tempfile`, `serial_test` to `[dev-dependencies]` in `src-tauri/Cargo.toml`.
- Document `scripts/add-steam-game.ts` and `scripts/generate-i18n-countries.ts` in `docs/development.md` under "Common tasks".
- Fix any missing/stale entries in `docs/architecture.md` component table — the current table mentions "TopBar" but the file is called `TopNotch.tsx`; verify and align.

**Files touched:** `README.md`, `CLAUDE.md`, `.gitignore`, `package.json`, `src-tauri/Cargo.toml`, `src-tauri/about.md` (new), `src-tauri/src/commands.rs`, `src/components/SettingsMenu.tsx`, `src/components/ScreenshotCarousel.{tsx,module.css}` (delete), `docs/architecture.md`, `docs/development.md`.

**Breaking changes:** none.

**Testability impact:** dev-dep additions unblock Wave 1 of `TEST_PLAN.md`.

---

### Batch B — Backend testability seams

**Why second:** the test plan explicitly depends on these traits/seams. Land
them before the test-writing task starts so tests don't lock in the old
shapes.

**Changes:**
- Create new `src-tauri/src/proc.rs` module:
  ```rust
  pub trait ProcSource {
      fn read_dir(&self) -> Vec<u32>;
      fn read_status(&self, pid: u32) -> Option<String>;
      fn read_cmdline(&self, pid: u32) -> Option<Vec<u8>>;
  }
  pub struct LinuxProcSource;
  pub fn find_children(src: &impl ProcSource, ppid: u32) -> Vec<u32> { ... }
  pub fn all_descendants(src: &impl ProcSource, root: u32) -> Vec<u32> { ... }
  pub fn find_process_by_cmdline(src: &impl ProcSource, needle: &str) -> Option<u32> { ... }
  pub fn find_processes_by_cmdline(src: &impl ProcSource, needle: &str) -> Vec<u32> { ... }
  ```
  Move the existing implementations from `game_process.rs` and `window_utils.rs` here, replacing the inline `std::fs::read_dir("/proc")` calls.
- Create an `ActionEffects` trait in `src-tauri/src/mqtt.rs` (or a new `src-tauri/src/effects.rs`):
  ```rust
  pub trait ActionEffects: Send + Sync {
      fn restart_launcher(&self);
      fn reboot_system(&self);
      fn shutdown_system(&self);
  }
  ```
  Production `RealEffects` wraps `app_handle.restart()` and `Command::new("systemctl")`; tests use a `RecordingEffects { calls: Mutex<Vec<&'static str>> }`. Refactor `mqtt::handle_action` to take `&dyn ActionEffects`.
- (Optional this batch) Inject a `Box<dyn Fn(...) -> Result<...>>` spawn closure into `GameProcessManager::launch` so `launch_steam`/`launch_proton`/etc. are unit-testable against `/bin/true`. Defer to Batch D if it makes the change too large.

**Files touched:** `src-tauri/src/proc.rs` (new), `src-tauri/src/effects.rs` (new), `src-tauri/src/game_process.rs`, `src-tauri/src/window_utils.rs`, `src-tauri/src/mqtt.rs`, `src-tauri/src/lib.rs`.

**Breaking changes:** none externally; internal Rust signatures shift. The `ActionEffects` injection means `lib.rs` constructs a `RealEffects` and threads it into the MQTT thread spawner.

**Testability impact:** unblocks `TEST_PLAN.md` sections 2 (Rust unit tests for `find_*`, `handle_action`).

---

### Batch C — Frontend testability seams

**Changes:**
- Extract `src/lib/dispatchAction.ts`:
  ```ts
  export function dispatchAction(
    action: ControllerAction,
    source: 'keyboard' | 'controller',
    state: LauncherState,
    actions: LauncherActions,
    ctx: { /* read-only signal snapshots */ },
    callbacks: { /* the side-effecting closures App.tsx owns */ }
  ): void
  ```
  Lift the body of the giant switch (currently `App.tsx:326-589`) into this function. App.tsx's `controller_input` and keyboard handlers become thin wrappers that gather `ctx`/`callbacks` and call `dispatchAction`.
- Consolidate `mediaEvents.ts`, `panelEvents.ts`, `playingViewEvents.ts` (and the dispatch portion of `settingsEvents.ts`) into a single `src/lib/eventBus.ts`:
  ```ts
  type EventMap = {
    media_input: MediaAction;
    panel_input: PanelAction;
    playing_subview_input: PlayingSubViewAction;
  };
  export function dispatchEvent<K extends keyof EventMap>(name: K, detail: EventMap[K]): void;
  export function subscribe<K extends keyof EventMap>(name: K, handler: (detail: EventMap[K]) => void): () => void;
  ```
  Keep `settingsEvents.ts` for the special-case `registerSettingsInputHandler` (single-active-handler) + `setSettingsInitialSubView` (one-shot hint); those have different semantics.
- Add a barrel `src/lib/index.ts` that re-exports the helpers.

**Files touched:** `src/App.tsx`, `src/lib/dispatchAction.ts` (new), `src/lib/eventBus.ts` (new), `src/mediaEvents.ts`, `src/panelEvents.ts`, `src/playingViewEvents.ts`, every component that imports the old event helpers (mostly `MediaOverlay`, `CenterPanel`, `PlayingView`).

**Breaking changes:** internal only (event name strings stay the same, so no IPC surface changes).

**Testability impact:** unblocks `TEST_PLAN.md` Wave 3 dispatcher matrix tests.

---

### Batch D — Backend modularization

**Changes:**
- Convert `mqtt.rs` into `mqtt/` with submodules:
  - `mqtt/mod.rs` — `spawn_mqtt_thread`, top-level setup, reconnect loop
  - `mqtt/state_payload.rs` — `build_state_payload`, the state struct, the per-leaf publish helper
  - `mqtt/actions.rs` — `handle_action`, command verb dispatch, `ActionEffects` calls
  - `mqtt/discovery.rs` — Home Assistant discovery configs and the per-entity emitters
  - `mqtt/topics.rs` — small helper that builds full topic strings from `topic_prefix` and `machine_id`
- Convert `game_process.rs` into `game_process/`:
  - `game_process/mod.rs` — `GameProcessManager`, `launch`, `stop`, `pause`, `resume`
  - `game_process/launchers.rs` — `launch_executable`, `launch_proton`, `launch_steam`, `launch_pcsx2`, `launch_duckstation` (or a per-variant `mod` each)
  - `game_process/monitor.rs` — child process wait/poll loop, `game_log` event emission
  - `game_process/signal.rs` — `kill_process_tree`, `pause_tree`, `resume_tree`
- Convert `config.rs` into `config/`:
  - `config/mod.rs` — `load_config`, `ensure_config`, `expand_tilde`, `read_log_level`, `register_game_asset_scheme`
  - `config/types.rs` — every serde struct and its defaults
- Inject the deferred spawn closure into `GameProcessManager::launch` from Batch B if not already done.

**Files touched:** every file under `src-tauri/src/`.

**Breaking changes:** none externally.

**Testability impact:** each new submodule gets its own `#[cfg(test)] mod tests`; matches the layout `TEST_PLAN.md` expects.

---

### Batch E — Frontend `App.tsx` slimming

**Why fifth:** larger change; depends on Batch C's `dispatchAction` extraction
to keep the diff readable.

**Changes:**
- Extract `src/hooks/useGameLifecycle.ts` — wraps the `game_started`/`game_stopped`/`game_log` Tauri listeners (currently `App.tsx:750-841`) and exposes a tiny API the root component consumes.
- Extract `src/hooks/useLockListener.ts` and `src/hooks/useOnlyGameListener.ts` for the MQTT-driven state changes (currently `App.tsx:828, 835`).
- Extract `src/hooks/useIdleController.ts` — owns the `idleActive`/`idleCountdownActive`/`inGameIdlePromptActive` signals, the 2-second tick interval (currently `App.tsx:854-940`), and the dismiss/wake debounce. Exposes the signals + a `dismiss(idleCurrentGameId)` callback for the `IdleOverlay` to invoke.
- Move the slideshow advance timer entirely into `IdleOverlay.tsx` (it duplicates state today).
- Extract `src/hooks/usePlaytime.ts` — wraps the playtime memo + 1Hz refresh logic (currently `App.tsx:170-200`).
- Audit whether `LauncherState.ingameMenuActive` can become a local signal in App.tsx; if so, remove it from the store.

**Files touched:** `src/App.tsx`, several new files under `src/hooks/`, `src/components/IdleOverlay.tsx`, possibly `src/store/index.tsx`.

**Breaking changes:** none.

**Testability impact:** App.tsx becomes a wiring component; each hook is independently testable with `@solidjs/testing-library`'s `renderHook` or `createRoot`.

---

### Batch F — Cross-cutting cleanup, release polish

**Changes:**
- Add `#[cfg(target_os = "linux")]` guards on `game_process`, `window_utils`, the `pactl` and `systemctl` calls in `commands.rs`. On non-Linux, those commands return `LauncherError::UnsupportedPlatform`.
- Add a graceful-shutdown path: `AppState::Drop` (or a `tauri::RunEvent::ExitRequested` hook) that signals the controller and MQTT threads to stop and joins them with a small timeout.
- Tighten `biome.json`: set `formatter.lineWidth: 100`, enable `linter.rules.style.useImportType`, `linter.rules.suspicious.noExplicitAny`. Spot-fix the few violations.
- Add SPDX headers (`// SPDX-License-Identifier: GPL-3.0-or-later`) to every source file. (Either by hand or a tiny script.)
- Add a `clippy.toml` with `cognitive-complexity-threshold = 30` and `too-many-arguments-threshold = 8`, and adopt `cargo clippy --all-features` for full coverage.
- Replace magic numbers with named constants per the NICE-1 list.
- Move repeated CSS modal/backdrop/animation patterns into `src/App.css` custom properties or a Panda recipe.
- Add a top-level `CHANGELOG.md` with a `0.1.0` section and the release notes shape we want going forward.
- Pin a Tauri CSP string in `tauri.conf.json` (e.g. `default-src 'self' tauri:; img-src 'self' tauri: https: data: blob: game-asset:; media-src 'self' tauri: https: data: blob: game-asset:; frame-src https://www.youtube-nocookie.com https://www.youtube.com; connect-src 'self' tauri:`) — verifying it doesn't break the YouTube IFrame or `game-asset://` first.
- Optional: add a Husky pre-commit hook running `bun run lint && bunx tsc --noEmit && cargo fmt --check`.

**Files touched:** broad but shallow.

**Breaking changes:** none externally; CSP may surface a missed allow-list rule that needs follow-up.

**Testability impact:** none directly, but Husky + biome strictness reduce regressions.

---

## Out of scope for this refactor (by design)

- **Adding tests.** That's the next task per the user's brief; the batches above land the seams the tests need, but the tests themselves will be a separate, dedicated effort.
- **Cross-platform support.** Linux-only is documented; the `cfg` guards in Batch F just make compile failures sane on non-Linux, not actually portable.
- **Renaming the Cargo crate to match `productName`.** The mismatch (`sidequest-launcher` vs `SideLauncher`) is intentional — the binary name is `sidequest-launcher` and the display name is `SideLauncher`. Worth a doc note but not a rename.
- **MQTT-over-TLS.** Documented as not-yet-implemented; defer to a later release.
- **Profiles / multi-user.** `ui.enableProfiles` is a placeholder flag with no real implementation; out of scope until a real user-management feature lands.

---

## Estimated effort

| Batch | Effort | Risk |
|---|---|---|
| A — Doc/config drift, dead code | ~30 min | None |
| B — Backend testability seams | ~2–3 h | Low (changes are mechanical) |
| C — Frontend testability seams | ~1–2 h | Low |
| D — Backend modularization | ~2–3 h | Low (no behaviour changes) |
| E — Frontend App.tsx slimming | ~2–3 h | Medium (touches input handling) |
| F — Cross-cutting cleanup | ~2 h | Medium (CSP needs verification) |
| **Total** | **~10–13 h** | |

Recommended cadence: A first, single review. Then B + C as a pair (testability
prep). Pause for review. Then D, E, F in order, with a review between each.

---

## Acceptance criteria

After every batch:

- `bun run lint` passes with no warnings.
- `bunx tsc --noEmit` passes.
- `cargo fmt --check` passes.
- `cargo clippy --all-targets -- -D warnings` passes.
- `bunx tauri dev` starts the launcher; the carousel renders; navigation
  works; a sample executable game launches; the in-game menu opens and exits.
- (After Batch A) `bun run lint`, `bunx tsc --noEmit`, `cargo test --no-run`
  all succeed (the last verifies new dev-deps are valid even without tests).

The end of Batch F is the gate for "ready for the test-writing task."
