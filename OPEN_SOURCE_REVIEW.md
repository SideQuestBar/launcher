# Pre-open-source review — SideQuest Launcher

Review date: 2026-06-11 (pass 1: review + safe fixes; pass 2: all
recommendations applied; pass 3: fresh-eyes regression review of both passes).
Scope: full codebase (Rust backend, SolidJS frontend, docs, CI, assets) ahead
of the public GPLv3 release.

This file is a working document — delete it before publishing the repo.

## Pass 3 verdict — no release blockers

A diff-level regression review of all ~120 changed files plus a fresh
consistency sweep found **no release blockers**. Everything it did find was
fixed on the spot:

- **Tab/Space leak in the settings menu** (introduced by the pass-1 keyboard
  gate): Tab could walk WebKit focus across the real buttons behind the
  overlay and Enter/Space could activate them. The gate now swallows those
  defaults, and Space mirrors X (about → licenses) in SettingsMenu.
- Asset allowlist extended with `avif`/`bmp` so pre-existing installs using
  those cover formats don't break (the allowlist itself is new behaviour —
  noted for the release notes).
- `signal_pgid(0)` guard (would have signalled the launcher's own process
  group — unreachable today, cheap insurance on a SIGKILL path).
- check-i18n placeholder comparison deduped (legit repeated placeholders in
  a translation no longer false-positive).
- The bundled first-run config template caught up with `config.yaml.example`
  (controller.vibration, logging.retentionDays + timestamped-filename note,
  updater dev/release wording, UI-flags phrasing).
- Doc/comment stragglers: TEST_PLAN rows for the renamed early-peek helpers
  and the effects-routed shutdown commands, new SEC-14 row (asset allowlist)
  + §18 gate, MQTT-22 throttle wording, `Launcher` enum name in
  development.md, architecture.md backend tree (audio.rs/util.rs, effects.rs
  label, allowlist mention), `enableProfiles` marked as reserved/no-op,
  UpdaterConfig prerelease-tag comment, UnsupportedPlatform doc comment,
  CHANGELOG log-filename + discovery selects, testing.md counts + Historical
  disclaimer extended to §8–10, unused `licenses.title` i18n key removed,
  bug-report template log path corrected.

Everything else was verified clean: watcher-tail/finish_session parity with
the old code, pause/resume target selection per launcher type, TLS fail-closed
paths, publish-loop semantics, the App.tsx onMount/cleanup restructure, the
store memo extraction (including the mid-`produce` read), SettingsMenu's
store-read migration, all seven pinned CI action SHAs (verified against
upstream), YAML/JSON validity of every config/workflow/template file, the
DEFAULT_CONFIG template's commented YAML, bun.lock consistency, SPDX headers
on new files, and version sync across the three manifests.

---

## 1. Pass 1 — what was fixed

### Licensing / OSS hygiene

- **`LICENSE` replaced** — the previous file was OpenShot Video Editor's GPLv3
  variant: it contained a bogus "18. Exceptions" section granting *OpenShot's*
  GStreamer/FFmpeg linking exception and was missing the standard "How to
  Apply These Terms" appendix. Now the canonical 674-line GPLv3 text.
- `CONTRIBUTING.md`, `SECURITY.md`, `CODE_OF_CONDUCT.md`, issue templates,
  and a PR template added.
- `package.json`: added `author`, `repository`, `homepage`, `bugs`.
- `ci.yml`: unsigned build so fork PRs pass; `push` trigger limited to
  `master`. All GitHub Actions across every workflow pinned to commit SHAs.
- Deleted template leftovers (`public/tauri.svg`, `public/vite.svg`).

### Real bugs fixed

1. **Stale `stop_requested` flag could SIGKILL the next game**
   (`game_process/`) — `launch()` now clears it; regression test added.
2. **Duplicate Home Assistant discovery button** (`mqtt/discovery.rs`).
3. **Frontend logs never reached the log file in production** — `log:default`
   added to `capabilities/default.json`. **Verify with a release build.**
4. **Keyboard double-dispatch in the settings menu** (`App.tsx`) — Enter on
   the shutdown confirm used to invoke `system_shutdown` twice. App now
   yields the keyboard to SettingsMenu while it is open. A keyboard E2E spec
   (`e2e/test/specs/keyboard.e2e.ts`) pins the new behaviour — run it with
   the e2e setup locally.
5. **`all_descendants` could loop forever on cyclic `/proc` data** — visited
   set added, no-op test made real.
6. **"No games configured" idle text was near-invisible** (light-theme token
   on black).

Plus: config created 0600 (may hold MQTT credentials), KWin focus script
written race-safely, per-button-press logging demoted to debug.

### Documentation

Large drift pass: wrong config path family everywhere
(`~/.config/sidequest-launcher/` → `~/.local/share/bar.side-quest.launcher/`),
false updater claims, nonexistent "Restart launcher" in-game menu item,
wrong MQTT semantics (`cmd/slideshow`, `last_launch`, backoff sequence,
discovery entities), Steam exit-detection description, PCSX2 defaults,
Proton `extraEnv` allowlist, Vitest/happy-dom vs "Bun test/jsdom", stale
TEST_PLAN notes, ~40 comments stripped or corrected, i18n placeholder-parity
check added, ControlHint alt texts translated.

---

## 2. Pass 2 — all review recommendations applied

### Rust backend

- **MQTT TLS support**: new `mqtt.tls { enabled, ca_cert }` config
  (rumqttc `TlsConfiguration::Simple`, CA-verified, fails closed — no
  silent fallback to plain TCP). Config parse test added.
- **`allow_system_actions` now defaults to `false`** (remote
  shutdown/reboot over MQTT is opt-in). *Behaviour change for existing
  configs that relied on the old default.*
- **MQTT publish flood fixed**: `last_input` bumps are throttled to one
  publish per 2 s (`SharedLauncherState::bump_last_input`, tested), and the
  state publisher uses `try_publish` so a saturated queue can no longer
  wedge the publish loop or grow the channel unboundedly.
- **pause/resume signal the whole process group** for executable/Proton
  launches (new `process_group` field) — wrapper-script games now actually
  freeze; Steam/iso-scan keep single-PID behaviour.
- **Signals via `libc::kill`** (`util::signal_pid`/`signal_pgid`) instead of
  forking `/usr/bin/kill` (~10 fewer process spawns per stop, real errno).
- **Dedups**: one `finish_session()` watcher tail (the three copies had
  already diverged once); one shared `lock_or_recover` in `util.rs`; one
  `extract_id`; `system_shutdown`/`system_restart` commands routed through
  `ActionEffects` (single implementation with the MQTT path); the
  previously-unused `RecordingEffects` fake now backs three dispatch-table
  tests incl. the ack-before-restart ordering.
- **State simplification**: `SharedLauncherState` fields are plain `Mutex`
  (the per-field `Arc`s were never cloned); `controller_count` is an
  `AtomicUsize`; ownership rules documented on the struct; Idle→Menu
  promotion happens under a single status-lock acquisition
  (`select_game`, tested — was a benign TOCTOU).
- **One early-boot config parse** (`read_early_peek` returning `EarlyPeek`)
  instead of four file reads + YAML parses.
- **Asset schemes serve only media extensions** (png/jpg/jpeg/gif/webp/svg) —
  `config.yaml`, `playtime.json`, and logs are no longer reachable via
  `app-asset://` even if the CSP regressed. Tested.
- `pactl` volume code moved to `audio.rs` (with a parse test); commands.rs
  test module moved to the bottom; dead non-Linux command variants removed
  (the crate is Linux-only via `compile_error!`).
- `Cargo.toml`: `crate-type = ["rlib"]` (mobile residue dropped, incl.
  `cfg_attr(mobile)`), `[profile.release]` with `strip` + thin LTO.
  **Note: do one `bun run tauri:build` locally to confirm the AppImage still
  bundles with rlib-only + the release profile before tagging.**

### Frontend

- **PandaCSS removed entirely**: `src/theme/` (~840 dead lines),
  `panda.config.ts`, `postcss.config.cjs`, `components.json`,
  `@pandacss/dev`, the codegen `prepare` step, tsconfig/styled-system
  references, and the `@layer` line. Also dropped: `clsx` (→ `classList`),
  `vite-plugin-solid-svg` + the `*.svg` module declaration, the unused
  `@tauri-apps/plugin-updater` JS package, and 16 unreferenced `xbox_*.png`
  assets. `bun.lock` regenerated.
- **Store dedups**: one exported `DEFAULT_UI_CONFIG` (was 3 copies + 2
  fixtures); `filteredGames`/`currentGame` derived once in the store
  (was 5 copies); SettingsMenu reads `state.uiConfig` instead of
  re-invoking `get_ui_config`; one `dismissIdleOverlay()` (was 3 copies).
- **`onCleanup` registered synchronously** in `App.tsx` (was after `await`,
  so it never ran — listeners/intervals leaked in tests/HMR).
- Keyboard idle-dismiss now calls `preventDefault()` like its sibling path.
- Z-index values centralized as CSS variables in `App.css` with one layering
  comment; duplicate `dialogIn`/`contentIn`/`bounce` keyframes moved to the
  global block.

### Verification (both passes)

- `cargo fmt --check` ✓, `cargo check` (lib + bin) ✓,
  `cargo clippy --all-targets -- -D warnings` ✓ (compiles + lints all unit
  tests, including the ~10 new ones).
- `tsc --noEmit` ✓, `biome check` ✓, `vitest run` ✓ (111/111),
  i18n key + placeholder parity ✓.
- **Not executed here** (environment limits): `cargo test` run,
  `bun run test:rust:integration`, `bun run test:e2e`, and a full
  `bun run tauri:build`. Run all four locally before tagging.

---

## 3. Still needs you (manual, can't be done from here)

1. **Squash history and purge remote prerelease tags.** Seven `prerelease-*`
   GitHub releases pin the old 17-commit chain — delete them
   (`gh release delete <tag> --cleanup-tag`), squash, force-push. Set the
   public author email when recreating the initial commit if preferred.
2. **Decide on `maxwell_the_cat_dingus.glb`** — its CC-BY listing has a
   broken provenance chain (uploader can't source the cat photo texture).
3. **Verify/credit `gamepad1-4.png`** in `scripts/generate-licenses.ts`.
4. **Replace the favicon** — `src/assets/logo.svg` is the SolidJS logo.
5. **Run locally**: `bun install` (sanity), `bun run test:all`,
   `bun run tauri:build`, and verify frontend logs land in the log file in
   that release build.
6. **Note the two deliberate behaviour changes** when announcing:
   `mqtt.allow_system_actions` now defaults to `false`, and TLS is available
   via `mqtt.tls`.
7. **Delete this file.**
