# SideLauncher - Test Plan

**Version:** 1.0.0
**Last updated:** 2026-05-22
**Scope:** Manual functional QA, automated unit/integration tests, hardware/environment compatibility, and performance/stability.

This plan enumerates test areas derived from the codebase, with detailed cases and edge cases per area. Test IDs follow `AREA-NN` (e.g. `LAUNCH-12`). Severity codes: **P0** (blocker), **P1** (must pass before release), **P2** (should pass), **P3** (nice to have).

---

## 0. Test infrastructure

### 0.1 Environments

| Env | Purpose | Build |
|---|---|---|
| Dev (debug) | Engineer laptop, hot reload | `bun tauri dev` (windowed, devtools open, `./config.yaml` override active) |
| Staging cabinet | Pre-release smoke + perf | `bun run tauri:build` (fullscreen, cursor hidden) on a representative cabinet |
| Production cabinet | Field test | Released AppImage on real venue hardware |

Each environment must be tested against at least one Hyprland, one Sway, one KDE/Wayland, and one X11 host. See §10 for the matrix.

### 0.2 Fixtures

- `config.yaml` minimal (single category, single executable game).
- `config.yaml` rich (every section populated, ≥3 categories, ≥30 games, all 5 launcher types, idle slideshow enabled with a non-empty `bottomLabel`).
- `config.yaml` malformed (missing required field, wrong types, invalid enum value, non-UTF-8 bytes).
- `games/` asset directory with sample cover/logo/background/screenshots, including: missing files, files with non-ASCII names, files >50 MB, 0-byte files, files with wrong extension.
- A canned MQTT broker (Mosquitto in Docker) for §5.
- A "nop" executable game (`sleep 9999`) for non-graphical lifecycle tests.
- A "noisy" executable game that prints 10k stdout lines/s for log-throughput tests.
- A "crashy" executable game that exits with non-zero status after 1s.
- A throwaway Steam account / known free Steam appId for §3.1.

### 0.3 Tooling

- **Rust unit tests**: `cargo test --workspace` (`tempfile` + `serial_test` already in `[dev-dependencies]`).
- **Rust integration tests**: `src-tauri/tests/` (see §11).
- **Frontend tests**: Vitest + `@solidjs/testing-library` (`bun run test:unit`) for store + helpers (see §11).
- **E2E**: WebDriver via `tauri-driver` for full-app smoke; or an external host script that drives the app via simulated keyboard + the canned MQTT broker.
- **Lint gates**: `bun run lint`, `bun run typecheck`, `bun run i18n:check`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`. The `.githooks/pre-commit` script runs the staged-files subset locally.

---

## 1. Application bootstrap & configuration loading

### 1.1 Config discovery

| ID | Case | Expected | Severity |
|---|---|---|---|
| BOOT-01 | First run, no `~/.local/share/bar.side-quest.launcher/config.yaml` | `DEFAULT_CONFIG` template written; app starts; `<app-data>/games/` created | P0 |
| BOOT-02 | Debug build with both `./config.yaml` and `~/.local/share/bar.side-quest.launcher/config.yaml` | `./config.yaml` takes priority; log line confirms which path was used | P1 |
| BOOT-03 | Release build with `./config.yaml` present | The user-config path is used (cwd lookup is debug-only) | P1 |
| BOOT-04 | Config path with `~/` in `proton.steamRoot`, `prefixRoot`, game asset URLs | `expand_tilde()` resolves to `$HOME/...` | P1 |
| BOOT-05 | Config has `mqtt.machine_id` unset | Falls back to `hostname`; MQTT topic uses that value | P1 |
| BOOT-06 | `hostname` returns empty string or errors | App logs warning; MQTT either disabled or uses safe placeholder; app does not panic | P2 |
| BOOT-07 | `<app-data>` directory creation fails (read-only fs) | Surfaced as fatal startup error with actionable message | P2 |

### 1.2 Config validation (negative tests)

| ID | Case | Expected | Severity |
|---|---|---|---|
| BOOT-10 | Missing required `games` array | Hard fail at startup; clear error in stderr / log | P0 |
| BOOT-11 | Game missing `id` or `title` | Specific serde error pointing at the offending entry | P0 |
| BOOT-12 | Duplicate game `id`s | Either rejected at load, or last-write-wins with a warning - must be deterministic; document and assert the chosen behavior | P1 |
| BOOT-13 | Unknown `launcher.type` | Serde rejects with field name | P0 |
| BOOT-14 | Empty `categories` array, non-empty games | Document and assert: do all games appear in a synthesized "All" tab, or fail to load? Test the documented outcome | P1 |
| BOOT-15 | Game references a non-existent `categoryId` | Documented behavior (skipped vs. moved to Other vs. fail) | P1 |
| BOOT-16 | Game `country` not a known ISO code | CenterPanel still renders without crashing; flag falls back to code text | P1 |
| BOOT-17 | `launchDelaySecs: 0` | Pre-launch countdown skipped; transition straight to Launching | P1 |
| BOOT-18 | `launchDelaySecs: 60` | Countdown clamps or honors 60; no overflow in dot animation | P2 |
| BOOT-19 | YAML with tabs vs. spaces; CRLF; BOM | Loaded correctly | P2 |
| BOOT-20 | Config file >5 MB | Loaded without UI freeze | P3 |
| BOOT-21 | Config file is a symlink | Followed | P3 |
| BOOT-22 | Config parse fails on cabinet (no terminal) | `<app-data>/config.error.txt` written with config path + serde error; process exits with code 1; operator can SSH in and find the sidecar | P1 |
| BOOT-23 | `logging.file` set to `~/sidequest.log` | Log file written to that path (not the default under app-data); tilde expansion applied | P1 |
| BOOT-24 | `--log-file <PATH>` CLI flag | Overrides `logging.file`; precedence verified | P1 |

### 1.3 Defaulting

| ID | Case | Expected | Severity |
|---|---|---|---|
| BOOT-30 | `runners` section omitted | All defaults applied: `pcsx2-qt` with `["-bigpicture","-fullscreen"]`; `duckstation-qt` with `["-fullscreen"]`; `~/.steam/root`, `Proton - Experimental`, `~/.proton` | P1 |
| BOOT-31 | `ui` section omitted | Defaults: volume on, restart on, restart-launcher on, shutdown on, profiles off, clock off, `timeFormat: "24h"`, `uiScale: 1.0`, launchDelay 5s, playtime tracking off, idle off (`idleTimeoutSecs=0`, `slideDurationSecs=30`, empty bottom label), `inGameMenu.{showSettings,showHelp,showAboutGame}` all `true` | P1 |
| BOOT-32 | Partial `ui` (e.g. only `notch`) | Only specified fields override defaults | P1 |
| BOOT-33 | `ui.languages: null` | Picker shows all 3 (en, de, fr) | P2 |
| BOOT-34 | `ui.languages: []` | Picker hidden or all-locked; document and assert | P2 |
| BOOT-35 | `ui.uiScale: 0.3` | Clamped to `0.5`; root font size matches | P2 |
| BOOT-36 | `ui.uiScale: 3.5` | Clamped to `2.0` | P2 |
| BOOT-37 | `ui.timeFormat: "12h"` with `showClock: true` | BottomBar clock renders 12-hour format | P2 |
| BOOT-38 | `controller.vibration: false` | Launcher boots with rumble disabled; Settings preference reflects it unless overridden by `localStorage.vibration` | P1 |
| BOOT-39 | `inGameMenu.showSettings: false` | In-game menu item list omits Settings | P1 |

### 1.4 Initial data load

| ID | Case | Expected | Severity |
|---|---|---|---|
| BOOT-40 | App emits LoadingScreen until `get_games`, `get_categories`, `get_ui_config`, `get_playtimes`, `get_volume` have all resolved | No flicker of empty main view; loader removed atomically | P1 |
| BOOT-41 | Image preload (`coverUrl`, `logoUrl`, `backgroundUrl`) | Failures don't block boot; `<img onerror>` fallback path exercised | P1 |
| BOOT-42 | `getVersion()` from Tauri matches `Cargo.toml` and `tauri.conf.json` | Matches; assert in unit test | P2 |

---

## 2. Main UI - navigation & rendering

### 2.1 GameCarousel

| ID | Case | Expected | Severity |
|---|---|---|---|
| UI-01 | `nav_left`/`nav_right` cycles selection within current category | Selected index updates; cover scroll animates; bounds wrap or clamp per spec | P0 |
| UI-02 | `lb`/`rb` cycles category | Active tab changes; selected game resets to category's first | P0 |
| UI-03 | Single category | `lb`/`rb` no-op (no crash) | P1 |
| UI-04 | Single game in a category | Nav within category no-op | P1 |
| UI-05 | Category with 0 games | Tab still selectable, panel shows graceful empty state | P1 |
| UI-06 | Auto-repeat: hold `nav_right` | First step at 400 ms, subsequent at 100 ms | P1 |
| UI-07 | Mixed cover aspect ratios | Carousel scales without overlap | P2 |
| UI-08 | 100+ games in one category | Scroll perf ≥ 60 fps on staging cabinet (see §12) | P2 |
| UI-09 | `only_game` mode active | Carousel shows exactly one cover; tabs hidden; nav is no-op | P1 |

### 2.2 CenterPanel

| ID | Case | Expected | Severity |
|---|---|---|---|
| UI-20 | Game with `logoUrl` | Logo image rendered; title hidden | P1 |
| UI-21 | Game without `logoUrl` | Title text rendered | P1 |
| UI-22 | Country `ENG`/`SCT`/`WAL` | Tag-flag emoji shown (not letters) | P2 |
| UI-23 | Country = `JP` | 🇯🇵 regional indicator rendered | P1 |
| UI-24 | Country = `XX` (unknown) | Fallback text or flag-of-the-world; no crash | P1 |
| UI-25 | `qrUrl` set, `qrLabel` set | QR rendered with label below | P1 |
| UI-26 | `qrUrl` not set | QR area collapses gracefully | P1 |
| UI-27 | Long description (≥10 paragraphs) | Scroll-up/down via `panel_input` works; no clipping | P1 |
| UI-28 | `enablePlaytimeTracking: true` and prior playtime exists | Hours/minutes shown next to players | P1 |
| UI-29 | `enablePlaytimeTracking: false` | Playtime hidden even if `playtime.json` has data | P1 |
| UI-30 | `tags: []` | No chip strip; layout doesn't shift weirdly | P2 |

### 2.3 Background, BottomBar, TopNotch

| ID | Case | Expected | Severity |
|---|---|---|---|
| UI-40 | Crossfade between two backgrounds on selection change | Two-layer transition; previous fades out without flash | P1 |
| UI-41 | Game without `backgroundUrl` | Either solid color or last background remains; no broken-image | P1 |
| UI-42 | `controllerCount` 0/1/2/3/4 | 0/1/2/3/4 slot icons lit | P1 |
| UI-43 | `controllerCount` >4 | Capped at 4 visible; no crash | P2 |
| UI-44 | Context-sensitive control hints change with view | Hints reflect current view (main vs. settings vs. media) | P1 |
| UI-45 | `showClock: true` | Clock visible; updates each minute; no jitter on second tick | P2 |
| UI-46 | `notch.image` set | Image renders; title visible if also set | P2 |
| UI-47 | Both `notch` fields unset | Notch hidden | P2 |

### 2.4 LoadingScreen

| ID | Case | Expected | Severity |
|---|---|---|---|
| UI-60 | Slow disk / slow image preload | LoadingScreen visible until done; no clipped or duplicated spinner | P2 |

---

## 3. Game launching

### 3.1 Steam launcher

| ID | Case | Expected | Severity |
|---|---|---|---|
| LAUNCH-01 | Valid `appId`, Steam already running | `xdg-open steam://rungameid/<id>` succeeds; reaper PID detected within 15 s | P0 |
| LAUNCH-02 | Valid `appId`, Steam not running | Steam launches first; reaper still detected within 15 s window | P1 |
| LAUNCH-03 | `appId` not owned by user | Steam shows error; SideLauncher times out detecting reaper, returns to Menu state with surfaced error | P1 |
| LAUNCH-04 | `xdg-open` not installed | Launch fails with `processSpawnFailed`; user sees error; status returns to Menu | P1 |
| LAUNCH-05 | Reaper PID never found in 15 s | Status returns to Menu; `game_started` not emitted; user sees error | P1 |
| LAUNCH-06 | Game exits while still in 500 ms poll window | Either detected and immediately stopped, or detected via `process_exists` poll loop | P2 |
| LAUNCH-07 | Steam family-share running same appId via reaper | Detection picks one PID and monitors it consistently | P3 |
| LAUNCH-08 | `appId: 0` in config | `launch_game` returns `processSpawnFailed` with "Invalid Steam appId 0…" before any `xdg-open` runs (avoids accidentally launching Spacewar) | P1 |
| LAUNCH-09 | User clicks Stop during the 120 s discovery window | `stop_requested` flips inside one poll interval (≤500 ms); watcher aborts; `kill_steam_app` sweeps any AppId-matching PIDs that did appear; status returns to Menu | P1 |

### 3.2 Executable launcher

| ID | Case | Expected | Severity |
|---|---|---|---|
| LAUNCH-10 | Valid `path`, no args | Spawns; stdout/stderr captured to `game_log` events line-by-line | P0 |
| LAUNCH-11 | Valid `path`, with `args` | Args passed correctly (validate via `/proc/<pid>/cmdline`) | P0 |
| LAUNCH-12 | `path` does not exist | `processSpawnFailed`; error toast/log; status returns to Menu | P0 |
| LAUNCH-13 | `path` exists but not executable | `processSpawnFailed`; same UX as above | P1 |
| LAUNCH-14 | `path` with spaces / Unicode in name | Spawns correctly; cmdline preserves bytes | P1 |
| LAUNCH-15 | Game exits with non-zero | `game_stopped { exit_code: Some(N) }` emitted | P1 |
| LAUNCH-16 | Game exits with signal | `game_stopped { exit_code: None }` (or signal-encoded - assert spec) | P1 |
| LAUNCH-17 | Game emits 10k log lines/sec | No UI hang; no unbounded memory growth in renderer (see PERF-04) | P2 |
| LAUNCH-18 | Game emits non-UTF-8 bytes | BufReader handles lossy decode without panic | P2 |
| LAUNCH-19 | Game writes nothing to stdout/stderr | Process monitor still completes; `game_stopped` fires on exit | P1 |
| LAUNCH-20 | Long-lived game (24h) | Process monitor thread doesn't leak; FDs stable | P2 |

### 3.3 PCSX2 launcher

| ID | Case | Expected | Severity |
|---|---|---|---|
| LAUNCH-30 | Default appimage `pcsx2-qt` on PATH | Launches with `["-bigpicture","-fullscreen", isoPath]` | P0 |
| LAUNCH-31 | Custom `runners.pcsx2.appImage` (absolute path) | Used | P1 |
| LAUNCH-32 | Custom `defaultArgs` plus per-game `extraArgs` | Both applied in correct order | P1 |
| LAUNCH-33 | `isoPath` doesn't exist | Spawn may succeed; pcsx2 errors. Document: SideLauncher should still mark Menu after pcsx2 exits | P1 |
| LAUNCH-34 | `isoPath` with non-ASCII chars | Iso-scan in `/proc` matches the cmdline | P1 |
| LAUNCH-35 | pcsx2 forks/re-execs (Qt re-fork) | iso-scan recovers PID and monitors it | P1 |
| LAUNCH-36 | pcsx2 binary missing | `processSpawnFailed` returned cleanly | P1 |

### 3.4 DuckStation launcher

| ID | Case | Expected | Severity |
|---|---|---|---|
| LAUNCH-40 | Default `duckstation-qt` with `["-fullscreen", isoPath]` | Launches | P0 |
| LAUNCH-41 | Same edge cases as pcsx2 | Same expectations | P1 |

### 3.5 Proton launcher

| ID | Case | Expected | Severity |
|---|---|---|---|
| LAUNCH-50 | Default Proton Experimental, fresh prefix | Prefix dir auto-created; game launches | P0 |
| LAUNCH-51 | Existing prefix | Reused; no overwrite | P1 |
| LAUNCH-52 | `STEAM_COMPAT_DATA_PATH`, `STEAM_COMPAT_CLIENT_INSTALL_PATH` set | Verifiable via `/proc/<pid>/environ` | P1 |
| LAUNCH-53 | Custom `runners.proton.version` not installed | Specific error pointing at missing version | P1 |
| LAUNCH-54 | `exe` parent dir doesn't exist | cwd left at default; game still tries to spawn | P2 |
| LAUNCH-55 | `extraEnv` overrides one of the auto-set vars | Last-write-wins per spec; document + test | P1 |
| LAUNCH-56 | `extraArgs` order preserved | First passed to proton, then to exe per Proton spec | P1 |
| LAUNCH-57 | Proton itself exits 0 immediately | `game_stopped` fires with exit code | P2 |
| LAUNCH-58 | Game has cyrillic / Chinese chars in path | Spawns without mojibake | P2 |

### 3.6 Common launching behavior

| ID | Case | Expected | Severity |
|---|---|---|---|
| LAUNCH-70 | Two consecutive `launch_game` calls | Second returns `alreadyRunning` error; UI surfaces error; first game keeps running | P0 |
| LAUNCH-71 | Pre-launch countdown active, B pressed | `cancel_pre_launching` invoked; status → Menu; no spawn | P0 |
| LAUNCH-72 | Pre-launch countdown active, controller disconnected mid-count | Countdown continues; `cancel` still possible via keyboard | P1 |
| LAUNCH-73 | `launchDelaySecs: 0` | LaunchCountdown component skipped entirely | P1 |
| LAUNCH-74 | Launch then quit Settings open during countdown | Countdown still completes / cancels per spec | P2 |
| LAUNCH-75 | `notify_pre_launching` then `launch_game` race | One state transition path; no stuck status | P2 |
| LAUNCH-76 | After game exits, launcher refocuses within ~200 ms | Window comes to front per compositor (see §10) | P0 |
| LAUNCH-77 | After game exits, `playtime.json` updated atomically | `playtime.tmp` → rename; tmp file `sync_all()`'d before rename so power loss doesn't truncate; no partial writes if killed | P1 |
| LAUNCH-78 | `stop_game` called while game's `wait()` is in progress | Watcher already took the `Child` out of the mutex with `.take()`, so `stop()` does not block; falls through to `kill -9 -<pgid>` and the watcher's `wait` returns shortly after | P0 |

---

## 4. Game runtime - pause/resume/stop/in-game menu

### 4.1 Guide button (open in-game menu)

| ID | Case | Expected | Severity |
|---|---|---|---|
| RT-01 | Press Guide while game running, not paused | Rust SIGSTOPs game directly (no WebKit dispatch); `open_ingame_menu` runs; launcher window raised; status `Overlay` | P0 |
| RT-02 | Press Start (Menu fallback) on pad without Mode reporting | Same as RT-01 | P1 |
| RT-03 | Press Start while game NOT running, view = main | Opens the Settings menu on its main list (consistent with the in-game Start convention); never SIGSTOPs anything | P1 |
| RT-04 | Press Guide twice quickly | Idempotent; second press no-ops | P1 |
| RT-05 | Press Guide while game in pre-launch countdown | Cancels countdown? Or ignored? Document and test | P2 |

### 4.2 Close-game flow

| ID | Case | Expected | Severity |
|---|---|---|---|
| RT-10 | In-game menu → A | `close_ingame_menu(false)`; SIGCONT; launcher hides; game refocused after 150 ms | P0 |
| RT-11 | In-game menu → B → A on close-confirm (default focus = Cancel) | Returns to in-game menu | P0 |
| RT-12 | In-game menu → B → nav_left → A (Close Game) | `close_ingame_menu(true)`; status `Exiting`; `ClosingGameOverlay` shown | P0 |
| RT-13 | Game exits cleanly within 30 s | `game_stopped` event flips status to Menu; overlay dismisses | P0 |
| RT-14 | Game refuses to exit within 30 s | Force `stop_game` called; SIGKILL/process tree kill ensures dead | P0 |
| RT-15 | Force-stop kills entire process tree | Verify with `ps --forest` no orphan children remain | P1 |
| RT-16 | Game already exited before user confirms close | No double-stop error; status transitions cleanly | P1 |
| RT-17 | Network MQTT `close_game` action arrives mid-game | Same `Exiting` flow without UI affordance | P1 |
| RT-18 | Close-confirm dialog timeout / inactivity | Dialog stays open indefinitely; no auto-dismiss unless documented | P2 |

### 4.2a In-game menu visibility

The in-game menu's item list is gated by `ui.inGameMenu.{showSettings,showHelp,showAboutGame}` (all `true` by default). Resume and Exit are always present.

| ID | Case | Expected | Severity |
|---|---|---|---|
| RT-20 | All three flags `true` | Menu list: Resume, Settings, Help, About game, Exit game | P1 |
| RT-21 | `showSettings: false` | Settings entry omitted; Resume + Help + About game + Exit still present | P1 |
| RT-22 | `showHelp: false` | Help entry omitted; in-game menu cannot navigate to a help subview | P1 |
| RT-23 | `showAboutGame: false` | About-game entry omitted | P1 |
| RT-24 | All three flags `false` | Menu list reduces to Resume + Exit | P2 |
| RT-25 | Per-game `helpMd` set, `showHelp: true` | Help subview renders the game's `helpMd`, not the general `help.md` | P1 |
| RT-26 | Per-game `helpMd` absent, `showHelp: true` | Help subview falls back to the general `help.md` content (locale-aware per SETT-26/27) | P1 |

### 4.3 Pause/resume edge cases

| ID | Case | Expected | Severity |
|---|---|---|---|
| RT-30 | Pause Steam game | SIGSTOP applied to reaper; child Steam game also frozen via process group | P1 |
| RT-31 | Resume Steam game | SIGCONT applied; `focus_process` after 150 ms raises window | P1 |
| RT-32 | Pause Proton game | Whole proton process tree frozen | P1 |
| RT-33 | Resume Proton game | Restored; sound resumes; no zombie children | P1 |
| RT-34 | Game crashes while paused | `game_stopped` fires; overlay closes; no SIGCONT-on-dead-pid error | P1 |
| RT-35 | Pause when `kill -STOP` fails (dead PID or permission denied) | `game_paused` flag stays `false` - never desyncs from actual process state. Resume path no-ops. | P1 |

---

## 5. MQTT integration

### 5.1 Connection

| ID | Case | Expected | Severity |
|---|---|---|---|
| MQTT-01 | Valid host, port, no auth | Connects; ConnAck triggers initial state publish | P0 |
| MQTT-02 | Valid auth (user+pass) | Connects | P1 |
| MQTT-03 | Wrong password | Reconnect loop with exponential backoff (1→2→4→…→60 s); no busy spin in CPU | P1 |
| MQTT-04 | Host unreachable at startup | Launcher still boots; reconnect attempts continue with exponential backoff | P0 |
| MQTT-05 | Broker bounces (TCP RST) | LWT fires `availability=offline`; on reconnect launcher re-subscribes, re-sends discovery (if enabled), publishes `availability=online`, then state | P1 |
| MQTT-06 | `mqtt` section omitted | MQTT thread not started; no errors | P1 |
| MQTT-07 | Keepalive 30 s honored | TCP-level PINGREQ visible; no false disconnects on idle | P2 |
| MQTT-08 | Multi-launcher same `machine_id` | Documented behavior (last-publish wins for retained); test for state thrashing | P2 |

### 5.2 State publishes

| ID | Case | Expected | Severity |
|---|---|---|---|
| MQTT-20 | `state` field cycles `idle → menu → pre-launching → launching → playing → overlay → exiting → menu` across a typical game session | All transitions observable on subscribed topic; no missed states | P0 |
| MQTT-21 | `game` field reflects current selected/launched game id | Updates on `notify_selected_game` and `launch_game` | P1 |
| MQTT-22 | `last_input` is RFC3339 UTC | Validate with `chrono` parser; timestamp always updated, but input-driven publishes are throttled to one per ~2 s | P1 |
| MQTT-23 | `locked: true` on `lock` action | Reflected in next publish | P1 |
| MQTT-24 | `only_game` reflects `only_game` action | Set on first invoke; cleared on second invoke with same id | P1 |
| MQTT-25 | Retained flag on state topic | New subscriber gets last value immediately | P1 |
| MQTT-26 | QoS 1 publishes survive a single broker restart with persistent broker | Delivery confirmed | P2 |
| MQTT-27 | High-frequency input (joystick wiggle) | Channel drained per publish - burst of state changes coalesces to a single publish; identical successive payloads are skipped | P2 |
| MQTT-28 | Field names are `snake_case` | Payload keys are `state`, `game`, `last_input`, `locked`, `only_game`, `slideshow`, `in_game_idle_prompt_active` | P1 |
| MQTT-29 | Individual leaf topics under `state/<field>` | `state/state`, `state/game`, `state/locked` (`ON`/`OFF`), etc. published retained alongside the JSON | P2 |
| MQTT-30 | `availability` topic publishes `online` on connect, `offline` via LWT on ungraceful disconnect | Subscriber sees the transition when launcher is killed | P1 |
| MQTT-31 | `cmd_result` ack published per command | `{action, ok, message}` JSON published non-retained for both successful and rejected commands | P1 |
| MQTT-32 | `allow_system_actions: false` blocks `restart`/`reboot`/`shutdown` | Action ignored; `cmd_result` reports `ok: false`, message starts with `blocked:` | P1 |
| MQTT-33 | HA discovery messages on connect when `discovery: true` | Configs published retained to `<discovery_prefix>/<component>/sidelauncher_<machine_id>/<object>/config`; HA shows a single device with all entities | P1 |
| MQTT-34 | Per-command topic `cmd/launch_game` accepts plain string and JSON `gameId` | Both `celeste` and `{"gameId":"celeste"}` launch the game | P1 |
| MQTT-35 | `locked/set` topic accepts `ON`/`OFF`/`true`/`false` | Lock state matches payload regardless of casing | P1 |
| MQTT-36 | `topic_prefix` and `qos` config overrides honoured | Topics use the configured prefix; publishes/subscribes use the configured QoS | P2 |

### 5.3 Action subscriptions

| ID | Case | Expected | Severity |
|---|---|---|---|
| MQTT-40 | Publish to `cmd/restart` | App relaunches | P0 |
| MQTT-41 | Publish to `cmd/reboot` | `systemctl reboot` invoked; non-zero exit (e.g. polkit denied) surfaces as `LauncherError::Other("systemctl reboot exited with status …")` | P0 |
| MQTT-42 | Publish to `cmd/shutdown` | `systemctl poweroff` invoked; same status check as `reboot` | P0 |
| MQTT-43 | Publish to `cmd/lock` (alias `cmd/lock_toggle`) | `LockOverlay` shown; second toggle removes | P1 |
| MQTT-43a | Publish category id to `cmd/lock_category` | Carousel filtered to one category; second invoke with same id or one of the documented sentinels (`""`/`all`/`reset`/`clear`/`none`) clears | P1 |
| MQTT-43b | Publish to `cmd/unlock_category` (alias `cmd/clear_locked_category`) | Lifts the category lock unconditionally | P1 |
| MQTT-43c | Publish to `cmd/clear_only_game` (alias `cmd/reset_only_game`) | Lifts the `only_game` restriction unconditionally | P1 |
| MQTT-43d | Publish to `cmd/easter_egg` | Easter-egg overlay opens as if Konami was entered | P2 |
| MQTT-43e | Publish to `cmd/slideshow` (alias `cmd/start_slideshow`) | Idle slideshow starts immediately (subject to the same suppression rules: not while game running / locked / `only_game` / no eligible games) | P2 |
| MQTT-44 | Publish to `cmd/close_game` while playing | Game stopped via Exiting flow | P0 |
| MQTT-45 | Publish to `cmd/close_game` while not playing | No-op (or surfaced warning); no crash | P1 |
| MQTT-46 | Publish `valid-id` (or `{"gameId":"valid-id"}`) to `cmd/launch_game` | Pre-launch flow runs (countdown if configured) | P0 |
| MQTT-47 | `cmd/launch_game` with unknown id | `gameNotFound` returned; broker (or test consumer) sees no state-launching transition | P1 |
| MQTT-48 | `cmd/launch_game` while another game running | `alreadyRunning` error; no stuck launching state | P1 |
| MQTT-49 | Publish game id to `cmd/only_game` | Carousel filters; tabs hide | P1 |
| MQTT-50 | `cmd/only_game` for the same id twice | Mode toggles off | P1 |
| MQTT-51 | Malformed JSON payload | Error logged; subscriber thread keeps running | P1 |
| MQTT-52 | Publish to `cmd/<unknown_verb>` | Logged; ignored | P1 |
| MQTT-53 | Empty payload | Ignored, no panic | P1 |
| MQTT-54 | Command arrives during launching countdown | Documented precedence (e.g. `close_game` cancels countdown) | P2 |

---

## 6. Settings menu

### 6.1 Navigation

| ID | Case | Expected | Severity |
|---|---|---|---|
| SETT-01 | Open Settings from main view via Start (or `home` action) | View transitions to `settings`, main list shown; input router switches to settings handler | P0 |
| SETT-02 | nav_up/down moves focus through items | Wraps at top and bottom per spec | P1 |
| SETT-03 | A activates focused item | Subview opens (Help/About/Preferences) | P1 |
| SETT-04 | B from subview returns to main settings | Focus restored | P1 |
| SETT-05 | B from main settings returns to launcher main view | Input router restored to `App.tsx` | P1 |
| SETT-06 | Items hidden by `ui.allowVolumeControl/allowRestart/allowShutdown/enableProfiles` | Hidden items not focusable; nav skips them | P1 |
| SETT-07 | Press Y from main view | Settings opens straight into the Help subview (skips the menu list); `openedDirectly` mode is active | P0 |
| SETT-08 | B from Help when entered via Y shortcut | Closes the menu entirely back to the launcher main view (not back to the menu list) | P1 |
| SETT-09 | B from Help when entered via Start → Help menu item | Returns to the main settings list (existing behavior preserved) | P1 |
| SETT-10 | Y from any settings subview | Closes the menu back to the launcher main view (Y as quick exit) | P1 |

### 6.2 Help

| ID | Case | Expected | Severity |
|---|---|---|---|
| SETT-20 | First open writes `help.md` from bundled default | File appears in `<app-data>/help.md` | P1 |
| SETT-21 | Markdown renders via `marked` + `renderMarkdown` (DOM sanitiser) | Headings / lists / code formatted; `<script>`/`<iframe>`/`<style>`/`<object>` stripped; `on*` attributes removed; unsafe URI schemes on `href`/`src` cleared | P1 |
| SETT-22 | User-edited `help.md` reflected | Re-opening Settings → Help (or pressing Y) shows latest disk contents | P1 |
| SETT-23 | `help.md` deleted at runtime | Re-created on next open | P2 |
| SETT-24 | Malformed markdown | Renders as best-effort; no XSS (script tags stripped) | P1 |
| SETT-25 | Y → Help shortcut renders the same sanitised content as Start → Help menu item | Identical HTML between the two entry points | P1 |
| SETT-26 | Locale = `de`, `help-de.md` present | Help view renders the German file's content | P1 |
| SETT-27 | Locale = `de`, only `help.md` present (no `help-de.md`) | Falls back to `help.md` content | P1 |
| SETT-28 | Locale = `en` | Always uses `help.md` (never reads `help-en.md` even if present) | P1 |
| SETT-29 | Locale changes at runtime (Settings → Language) | App.tsx's `createEffect` over `locale()` re-fetches `get_help_content`; in-game-menu help fallback follows the new locale on next render | P1 |
| SETT-30 | `get_help_content` called with `locale = "../etc"` or other non-two-letter input | Backend's `normalise_locale` rejects it; falls back to default `help.md` (no path traversal) | P0 |
| SETT-31 | Per-game `helpMd` in config | Used as-is for the in-game Help subview when defined and non-blank; not subject to multi-lingual lookup (single string in YAML) | P1 |

### 6.3 About / Licenses

| ID | Case | Expected | Severity |
|---|---|---|---|
| SETT-40 | About shows current `getVersion()` | Matches `Cargo.toml`/`tauri.conf.json` | P1 |
| SETT-41 | About → X opens Licenses | Bundled `licenses.json` is parsed; three HTML tables rendered (Assets / JavaScript / Rust) with localised column headers from the `licenses.*` i18n keys | P1 |
| SETT-42 | About copy comes from `about.credit` i18n key | Present and translated per locale | P3 |
| SETT-43 | Licenses table renders package name as anchor when `url` is non-empty, plain text when empty | No broken-link state for blank URLs | P2 |
| SETT-44 | Section with zero rows | Renders the `licenses.emptySection` placeholder instead of an empty table | P2 |
| SETT-45 | `licenses.json` malformed / missing | `licensesError` flag set; "Failed to load license data" string from i18n shown; rest of Settings still works | P2 |
| SETT-46 | Switching language while Licenses subview is open | (Currently requires re-open) document expected behaviour | P3 |

### 6.4 Preferences

| ID | Case | Expected | Severity |
|---|---|---|---|
| SETT-60 | Language picker shows `en/de/fr` (or restricted list) | Honors `ui.languages` | P1 |
| SETT-61 | Selecting language re-renders all `t()` calls | Strings update without restart | P1 |
| SETT-62 | Choice persisted to `localStorage.lang` | Survives app restart | P1 |
| SETT-63 | Volume slider 0/50/100 | `pactl set-sink-volume` invoked with correct value | P1 |
| SETT-64 | Volume initial value matches `get_volume` | Slider preset correctly | P1 |
| SETT-65 | Hold nav_left at 0 / nav_right at 100 | Clamped; no negative or >100 | P1 |
| SETT-66 | `pactl` not installed | `set_volume`/`get_volume` return error; UI shows graceful fallback | P2 |
| SETT-67 | Volume slider step = 5 | Each tick moves 5 | P2 |
| SETT-68 | `set_volume` succeeds but `pactl` exits non-zero (e.g. broken sink config) | Frontend receives `LauncherError::Other("pactl set-sink-volume exited with status …")`; no silent success | P1 |
| SETT-70 | Vibration toggle row visible (third Preferences row) | Localised label from `settings.vibration`; on/off state pulled from `localStorage.vibration` with backend fallback | P1 |
| SETT-71 | Toggle vibration off via Settings | Subsequent nav events emit no rumble; `set_vibration_enabled(false)` invoked; `localStorage.vibration` set to `0`; survives launcher restart | P1 |
| SETT-72 | Toggle vibration on; pad without force-feedback support | UI flips to On but `gilrs` skips rumble silently (no crash, no warning spam) | P2 |
| SETT-73 | Easter-egg overlay opens | Backend's `vibration_suppressed` flag flips to `true` while the overlay is shown; nav rumble is suppressed even if the user has vibration enabled; flag clears on close | P2 |

### 6.5 System actions

| ID | Case | Expected | Severity |
|---|---|---|---|
| SETT-80 | Restart → confirm | `systemctl reboot` invoked; status checked (non-zero raises `LauncherError::Other`) | P0 |
| SETT-81 | Restart → cancel | Returns to Settings | P1 |
| SETT-82 | Shutdown → confirm | `systemctl poweroff` invoked; same status check | P0 |
| SETT-83 | Shutdown → cancel | Returns to Settings | P1 |
| SETT-84 | Without sudo / polkit policy | `systemctl` exits non-zero; frontend receives `LauncherError::Other(...)`; no crash; user sees error | P1 |
| SETT-85 | `allowRestart: false` | Item hidden | P1 |
| SETT-86 | `allowShutdown: false` | Item hidden | P1 |
| SETT-87 | "Restart launcher" entry visible in **main** Settings when `allowRestartLauncher: true` (default) and no game running | Item present; activates `app_handle.restart()` after confirm | P1 |
| SETT-88 | "Restart launcher" NEVER shown while a game is running | Item omitted from the menu regardless of `allowRestartLauncher` - restarting mid-session would lose progress | P1 |
| SETT-89 | `allowRestartLauncher: false` | Item hidden in all contexts | P1 |

---

## 7. Media overlay (screenshots)

| ID | Case | Expected | Severity |
|---|---|---|---|
| MEDIA-01 | Open MediaOverlay from main view (X button per spec) | Cycles through screenshots | P1 |
| MEDIA-04 | Screenshot image | Displayed; no controls | P1 |
| MEDIA-07 | nav_left/right cycles items | Wraps; thumbnail strip highlights current | P1 |
| MEDIA-08 | B returns to main view | Overlay torn down | P0 |
| MEDIA-12 | Game has zero screenshots | X-button gate (`hasMedia`) keeps the overlay closed | P1 |

---

## 8. Idle / screensaver overlay (game slideshow)

| ID | Case | Expected | Severity |
|---|---|---|---|
| IDLE-01 | `idleMode.idleTimeoutSecs > 0`, no input for that many seconds | Idle slideshow fades in; first slide is a randomly chosen game | P0 |
| IDLE-02 | Any keyboard or controller input dismisses | Overlay removed; input not re-dispatched as nav (consumed) | P1 |
| IDLE-03 | Mouse click dismisses | Overlay removed | P1 |
| IDLE-04 | Idle timer paused while game running | No idle overlay during gameplay | P0 |
| IDLE-05 | Idle timer paused while locked | No idle overlay when locked | P1 |
| IDLE-06 | Idle timer paused during pre-launch / settings / media | Per spec - assert | P1 |
| IDLE-07 | `idleTimeoutSecs: 0` | Idle mode disabled regardless of other fields; no overlay ever shown | P0 |
| IDLE-08 | `games: []` (empty list) | Overlay never activates even when `idleTimeoutSecs > 0` | P1 |
| IDLE-09 | Single game in `games` | Overlay activates, that game's slide is shown, advances back to itself after `slideDurationSecs` | P1 |
| IDLE-10 | Multiple games | Slides advance every `slideDurationSecs`; order is randomly shuffled per cycle; no game shown back-to-back across deck boundaries | P1 |
| IDLE-11 | `slideDurationSecs: 0` or negative | Treated as `1` (minimum); no zero-interval timer loop | P2 |
| IDLE-12 | `startDelaySecs: 10`, `slideDurationSecs: 30` | First slide stays for 40 s; subsequent slides for 30 s | P1 |
| IDLE-13 | Game with no image entries in `screenshotUrls` (only video URLs, or empty) | Game is excluded from the slideshow rotation entirely; only screenshot-bearing games are cycled. If no eligible games remain, the "no games configured" empty state is shown. | P1 |
| IDLE-14 | Game with `logoUrl` set | Logo image is the headline (instead of title text) | P1 |
| IDLE-15 | Game with `logoUrl` unset | Title text is the headline | P1 |
| IDLE-16 | Game with `tags` populated | Tag pills rendered under the metadata strip | P2 |
| IDLE-17 | `bottomLabel: "Press any button to play"` | Constant pulsing label rendered at the bottom of every slide for the entire slideshow | P1 |
| IDLE-18 | `bottomLabel: ""` | No bottom label rendered | P2 |
| IDLE-19 | Image URL 404s on a slide | Slide still renders (broken image is hidden behind scrim and metadata); next slide replaces it after `slideDurationSecs` | P2 |
| IDLE-20 | Slideshow runs for an extended period (e.g. 1 h with 30 s slides) | No memory leak from repeated image element creation; deck reshuffles cleanly | P1 |
| IDLE-21 | User presses a key/button to dismiss; quickly presses Enter again within 500 ms | Second press is swallowed (no game launches); after 500 ms inputs work normally again | P1 |
| IDLE-22 | Same as IDLE-21 but with a controller A button | A press inside the 500 ms cooldown is dropped; press after the cooldown launches normally | P1 |
| IDLE-30 | Game running, no controller input for `idleTimeoutSecs` | Launcher window raised; game paused (SIGSTOP); "Still there?" prompt visible with `Auto closing in XXX…` countdown; MQTT `in_game_idle_prompt_active: true` and `state: "overlay"` published | P0 |
| IDLE-31 | Player presses any controller button before timeout | `lastInputAt` resets; prompt does not appear | P0 |
| IDLE-32 | Player picks "Return to Game" (right, pre-selected) | Prompt closes; game resumed (SIGCONT); game window raised; MQTT flag clears; `state` returns to `"playing"` | P0 |
| IDLE-33 | Player picks "Close Game" (left) | Prompt closes; ClosingGameOverlay shown; game terminated; MQTT flag clears; `state` transitions to `"exiting"` then `"idle"` | P1 |
| IDLE-34 | Countdown reaches zero with no input | Auto-close fires once (not multiple times); identical effect to "Close Game" | P0 |
| IDLE-34a | Either path of "close from idle prompt" (auto-close OR user pick "Close Game") completes | Once `game_stopped` fires the slideshow re-arms immediately - no extra `idleTimeoutSecs` wait - provided idle mode is still enabled and the launcher isn't locked | P1 |
| IDLE-35 | Player presses B during prompt | Equivalent to "Return to Game" | P1 |
| IDLE-36 | Player presses Guide/Home during prompt | Equivalent to "Return to Game" | P2 |
| IDLE-37 | `idleTimeoutSecs: 0` while a game is running | Prompt never appears (mode disabled) | P1 |
| IDLE-37a | `postLaunchGraceSecs: 300`; launch a game and leave it idle for 250 s | Prompt does NOT appear (still inside grace window) | P1 |
| IDLE-37b | `postLaunchGraceSecs: 30`; launch a game and leave it idle for 30 + `idleTimeoutSecs` s | Prompt DOES appear (grace expired and inactivity threshold reached) | P1 |
| IDLE-37c | `postLaunchGraceSecs: 0` | No grace; the prompt may fire as soon as `idleTimeoutSecs` of inactivity elapses post-launch | P2 |
| IDLE-38 | `autoCloseCountdownSecs: 0` or 1 | Auto-close fires effectively immediately (clamped to ≥1 second by component) | P2 |
| IDLE-39 | Game stops via OS-level kill while prompt is active | Prompt is dismissed when `game_stopped` event fires; no orphan overlay | P1 |
| IDLE-40 | Launcher locked via MQTT while a game is running | Prompt does not appear regardless of inactivity (lock takes precedence) | P2 |
| IDLE-41 | MQTT publishes `slideshow: true` when overlay activates and `false` when dismissed | Subscribers see toggling boolean | P1 |
| IDLE-42 | MQTT publishes `in_game_idle_prompt_active: true` when prompt activates and `false` after Return / Close / auto-close | Subscribers see exactly one true→false cycle per occurrence | P1 |

---

## 9. Controller / keyboard input

### 9.1 Controller mapping

| ID | Case | Expected | Severity |
|---|---|---|---|
| INPUT-01 | South/East/West/North → a/b/x/y | Verify on Xbox One controller | P0 |
| INPUT-02 | Triggers (LeftTrigger/RightTrigger) → lb/rb | Note: `gilrs::Button::LeftTrigger` is the bumper, not analog | P1 |
| INPUT-03 | DPad → nav_* | All four directions emit corresponding `nav_*` action | P0 |
| INPUT-04 | Left stick X past ±0.5 → nav_left/nav_right | Debounced per (pad, axis) | P1 |
| INPUT-05 | Left stick Y past ±0.5 → nav_up/nav_down. gilrs 0.11 uses the SDL convention where Y-positive = stick pushed *down*, so the controller thread maps positive → nav_down and negative → nav_up. Pushing the stick up moves the cursor up, pushing down moves it down - verify on a real pad after any gilrs upgrade. | P1 |
| INPUT-06 | Mode (Guide) → home | When `xpadneo` or equivalent installed | P1 |
| INPUT-07 | Start (Menu) → home (fallback) | When Mode not reported | P0 |
| INPUT-08 | Auto-repeat for nav_* and lb/rb | 400 ms initial, 100 ms interval | P1 |
| INPUT-09 | Auto-repeat NOT applied to a/b/x/y/home | Single emit per press | P1 |
| INPUT-10 | Non-SDL device (keyboard mapped as gamepad) | Filtered out by `MappingSource::SdlMappings` check | P1 |
| INPUT-11 | Controller hot-plug | `controller_connected` event; count updates | P1 |
| INPUT-12 | Controller unplug while pressed | `controller_disconnected`; no stuck-key behavior | P1 |
| INPUT-13 | 4 controllers connected simultaneously | All four slot indicators lit; any pad navigates | P2 |
| INPUT-14 | Same input from any pad | Treated identically (no per-pad gating in main UI) | P2 |
| INPUT-15 | Stick noise around ±0.49 | Does not spam nav events | P1 |

### 9.2 Keyboard mapping

| ID | Case | Expected | Severity |
|---|---|---|---|
| INPUT-30 | Arrow keys → nav_* | Browser scroll prevented (`KB_PREVENT_DEFAULT`) | P0 |
| INPUT-31 | Enter/Space/Escape/Backspace → a/x/y/b | Confirmed. Note: Escape (mapped to `y`) opens the Help shortcut from the main view, mirroring the Y button. | P0 |
| INPUT-32 | Tab / Shift+Tab → rb/lb | Cycles category | P1 |
| INPUT-33 | Lowercase `a` and `b` only advance Konami | Do not trigger A/B actions | P1 |
| INPUT-34 | Uppercase `A`/`B` (Shift held) | Do not advance Konami nor trigger A/B (per spec) | P2 |
| INPUT-35 | Capture-phase listener | Works even when focus is on inner elements | P1 |
| INPUT-36 | Modifier combos (Ctrl+Tab, Alt+Enter) | Either ignored or dispatched per spec; document | P2 |
| INPUT-37 | Y from main view (controller or Escape on keyboard) | Emits `y` action; dispatcher opens Settings menu pre-seeded into the Help subview | P0 |
| INPUT-38 | Start from main view, no game running | Emits `home` action; dispatcher opens Settings menu on its main list | P0 |
| INPUT-39 | Start while game running | Emits `home` action; dispatcher opens the in-game menu (RT-01/RT-02 path), not the Settings menu | P0 |

### 9.3 Konami code

| ID | Case | Expected | Severity |
|---|---|---|---|
| INPUT-50 | `up,up,down,down,left,right,left,right,b,a` keyboard sequence | Easter-egg view opens | P2 |
| INPUT-51 | Same sequence from controller (DPad + B/A) | Easter-egg view opens | P2 |
| INPUT-52 | Sequence with extra keys interleaved | Resets if wrong key - assert spec (or tolerant) | P3 |
| INPUT-53 | Easter-egg dismissed by any input | Returns to main; placeholder torn down | P2 |

### 9.4 Input gating order

| ID | Case | Expected | Severity |
|---|---|---|---|
| INPUT-70 | Input received: idle active → consumed by idle dismiss | Does not dispatch nav | P1 |
| INPUT-71 | Easter-egg active → consumed | Does not dispatch nav | P1 |
| INPUT-72 | Close-confirm dialog → nav_left / nav_right / a / b / **home** processed | `home` (Guide) is treated as cancel - same as `b`. Other actions ignored. Verifies the dispatcher's explicit case in `src/lib/dispatchAction.ts`. | P1 |
| INPUT-73 | In-game menu → a/b/home processed | x/y ignored. Note: `home` from this state returns to the game (does not bounce back into the Settings menu). | P1 |
| INPUT-74 | Konami partial match → consumed by konami logic | Does not trigger normal actions | P2 |
| INPUT-75 | Pre-launch countdown → only `b` (cancel) processed | Other inputs ignored | P1 |
| INPUT-76 | Settings view → input dispatched to `dispatchSettingsInput` | Main view does not also receive | P1 |
| INPUT-77 | Media view → only nav and B handled | Other inputs ignored | P1 |

---

## 10. Window management & compositor compatibility

Test matrix - repeat the §10.x cases on each compositor:

| Compositor | Detection | Focus mechanism |
|---|---|---|
| Hyprland | `HYPRLAND_INSTANCE_SIGNATURE` env or `/tmp/hypr/` | `hyprctl dispatch focuswindow` |
| Sway | `SWAYSOCK` env | `swaymsg [title=…]/[pid=…] focus` |
| KDE/KWin Wayland | `XDG_CURRENT_DESKTOP=KDE` or `KDE_FULL_SESSION` | KWin scripting via `qdbus` + xdotool/wmctrl fallback |
| KDE/KWin X11 | Same | Same path; xdotool more reliable |
| GNOME Wayland | None of the above | WaylandUnknown branch (best-effort xdotool/swaymsg) |
| Plain X11 (i3, openbox) | Falls through to X11 branch | `xdotool search --pid` |

### 10.1 Launcher fullscreen / cursor

| ID | Case | Expected | Severity |
|---|---|---|---|
| WIN-01 | Release build on Hyprland | Launcher fullscreen, cursor hidden | P0 |
| WIN-02 | Release build on Sway | Launcher fullscreen, cursor hidden | P0 |
| WIN-03 | Release build on KDE Plasma Wayland | Launcher fullscreen, cursor hidden | P0 |
| WIN-04 | Release build on KDE Plasma X11 | Launcher fullscreen, cursor hidden | P0 |
| WIN-05 | Debug build | Windowed, devtools open, cursor visible | P1 |

### 10.2 Window focus on game start/exit

| ID | Case | Expected | Severity |
|---|---|---|---|
| WIN-20 | Game ends → launcher refocuses within ~200 ms | Verify on each compositor | P0 |
| WIN-21 | Open in-game menu → launcher window raised over game | On each compositor | P0 |
| WIN-22 | Resume from in-game menu → game window raised | After 150 ms delay; `focus_process` BFS finds child window | P0 |
| WIN-23 | KDE Focus Stealing Prevention set to High | DOCUMENTED FAIL - KWin scripting workaround should still succeed; if it doesn't, test confirms documentation in `docs/window-management.md` | P1 |
| WIN-24 | KDE FSP set to None or Low | All focus operations succeed | P0 |
| WIN-25 | Game has multiple windows (e.g. splash + main) | `focus_process` BFS picks one; user sees a real window (not splash that already closed) | P1 |
| WIN-26 | Hyprland `HYPRLAND_INSTANCE_SIGNATURE` env unset but `/tmp/hypr/` populated | Detection still works via dir scan | P1 |
| WIN-27 | Multiple Hyprland instances (`/tmp/hypr/<sig1>/`, `/tmp/hypr/<sig2>/`) | Picks active one or fails gracefully | P2 |

### 10.3 `WEBKIT_DISABLE_DMABUF_RENDERER`

| ID | Case | Expected | Severity |
|---|---|---|---|
| WIN-40 | Launcher started by `bun tauri dev` / `bun run tauri:build` | Env var set to `1`; window renders | P0 |
| WIN-41 | Launcher started without script (e.g. systemd unit) | Window may render blank on affected GPUs; document recommended unit env | P1 |

---

## 11. Static / unit / integration tests

These are the tests to add to the codebase, organized by module.

### 11.1 Rust - pure logic

The backend is now split into per-concern modules - `config/{mod,types}`, `game_process/{mod,launchers}`, `mqtt/{mod,actions,discovery,state,topics}`, plus `effects`, `playtime`, `proc`, `steam`, `controller`, `window_utils`, `logging`. The IDs below name the canonical module each test lives next to.

| ID | Module | Case |
|---|---|---|
| UNIT-R-01 | `config::expand_tilde` | `~/foo` → `$HOME/foo`; `~user/foo` (per spec); paths without `~` unchanged; `~` alone → `$HOME` |
| UNIT-R-02 | `config` | YAML round-trip for every launcher variant via serde |
| UNIT-R-03 | `config` | Default values applied when sections omitted (incl. `inGameMenu`, `uiScale`, `timeFormat`, `allowRestartLauncher`) |
| UNIT-R-04 | `lib::serve_app_data_file` | Path traversal (`../`, encoded `..%2F`, leading `/`, NUL byte) rejected with 403 / 400; symlink escapes rejected via post-canonicalise `starts_with(base)` check; mime inference for png/jpg/jpeg/gif/webp/svg/other; `app-asset://` (no subdir) and `game-asset://games/...` both resolve under the appdata sandbox |
| UNIT-R-04a | `lib::percent_decode` | Round-trips `%20`/`%2F`/`%25` etc.; returns `None` on truncated `%X` or invalid hex |
| UNIT-R-05 | `mqtt::topics` | Topic name composition with `machine_id` from config and from `hostname` fallback |
| UNIT-R-06 | `mqtt::actions` | Action JSON parser: malformed JSON, unknown action, missing `gameId` field; all aliases (`lock_toggle`, `reset_only_game`, `clear_locked_category`, `start_slideshow`) resolve correctly |
| UNIT-R-07 | `controller` | Axis-to-action conversion for ±0.0/±0.49/±0.5/±1.0 |
| UNIT-R-08 | `controller` | Auto-repeat scheduling (400 ms initial, 100 ms interval) - clock-injected |
| UNIT-R-09 | `controller` | Button-to-action map (table-driven) |
| UNIT-R-09a | `controller` | Polling loop honours the `shutdown: Arc<AtomicBool>` flag - set the flag, assert the thread exits within ~10 ms |
| UNIT-R-10 | `playtime::PlaytimeStore` | Atomic write: simulated mid-write panic leaves prior file intact; tmp file is `sync_all()`'d before rename |
| UNIT-R-11 | `playtime::PlaytimeStore` | Concurrent `add` calls accumulate correctly |
| UNIT-R-12 | `proc::find_children` / `all_descendants` / `find_processes_by_cmdline` | Driven by the `ProcSource` trait against a synthetic `FakeProc` fixture: PPid chains; missing entries; recursion termination; deterministic PID sort |
| UNIT-R-13 | `game_process::kill_process_tree` | All descendants signaled; root signaled last |
| UNIT-R-13a | `game_process::signal_succeeded` | Returns `false` for non-existent PIDs (ESRCH) and on permission denial (EPERM); returns `true` only when `kill(2)` reports the signal landed |
| UNIT-R-13b | `game_process::launchers::launch_steam` | `app_id == 0` returns `ProcessSpawnFailed` before any `xdg-open` runs |
| UNIT-R-14 | `commands::set_volume` | Clamping 0–100; non-zero `pactl` exit surfaces as `LauncherError::Other` |
| UNIT-R-14a | `commands::system_shutdown` / `system_restart` | Routed through the shared `ActionEffects` impl; spawn is deliberately fire-and-forget (`systemctl poweroff`/`reboot` don't return), spawn failure is logged |
| UNIT-R-14b | `commands::get_help_content` | `locale = Some("de")` reads `help-de.md` when present; falls back to `help.md` when absent; `locale = Some("../etc")` rejected by `normalise_locale` and falls back; `locale = None` and `locale = Some("en")` both go straight to `help.md` |
| UNIT-R-15 | `types::LauncherError` | Each variant serialises to the documented `{kind, message?}` JSON shape (Rust ↔ TS `LauncherError` type mirror) |
| UNIT-R-16 | `mqtt_state::SharedLauncherState` | Status transitions are valid (build a state-machine guard) |
| UNIT-R-17 | `window_utils::detect` | Env-fixture matrix (Hyprland via env-var OR `/tmp/hypr/`, Sway, KDE via `XDG_CURRENT_DESKTOP`/`KDE_FULL_SESSION`, generic Wayland, X11 default) |
| UNIT-R-18 | `effects::ActionEffects` (test impl) | `RecordingEffects` captures `restart_launcher`/`reboot_system`/`shutdown_system` calls; `mqtt::handle_action` test injects a fake to verify dispatch without hitting `systemctl` |
| UNIT-R-19 | `config::read_early_peek` (log level / file / retention) | Peek-only single parse: returns the fields for a healthy config; defaults for missing fields, malformed YAML, or unreadable file (never panics) |
| UNIT-R-20 | `logging::resolve_level` | CLI > env (`SIDELAUNCHER_LOG_LEVEL` > `RUST_LOG`) > config > compiled default precedence honoured |
| UNIT-R-21 | `config::UpdaterConfig` | Defaults (`enabled: false`, `channel: stable`, `checkDelaySecs: 30`); full block parse incl. `channel: prerelease`; rejects unknown channel; missing block uses defaults |
| UNIT-R-22 | `config::AutostartConfig` | Defaults (`enabled: false`, empty args); full block parse incl. args list |
| UNIT-R-23 | `config::read_early_peek` (autostart args) | Peek-only parse: returns args list when present, even when mandatory sections elsewhere are missing; empty vec for missing field / missing file (never panics) |
| UNIT-R-24 | `config::early_app_data_dir` | `$XDG_DATA_HOME` wins when set; falls back to `$HOME/.local/share/`; returns `None` when neither env var is set |
| UNIT-R-25 | `updater::endpoint_for` | Stable channel resolves to `releases/latest/download`; prerelease channel resolves to `rolling-prerelease`; both target the canonical repo |

### 11.2 Frontend - pure logic

| ID | Module | Case |
|---|---|---|
| UNIT-F-01 | `lib/media::classifyMedia` | Currently returns `{ kind: 'image', url }` for every input - wrapper kept so a future video format can re-introduce classification without churning callers. Test: always returns `'image'`. |
| UNIT-F-02 | `lib/markdown::renderMarkdown` | `marked` output is run through the DOM-based sanitiser; `<script>`/`<iframe>`/`<style>`/`<object>` etc. removed; `on*` attributes stripped; `href`/`src` with `javascript:` / `data:` / unknown schemes cleared; safe schemes (`https:`, `mailto:`, `game-asset:`, `app-asset:`, fragments, root-relative) preserved |
| UNIT-F-03 | `lib/country::resolveCountry` | 2-letter ISO → regional indicator pair; ENG/SCT/WAL → hand-crafted tag-sequence flag; unknown / non-2-letter → raw input + blank flag |
| UNIT-F-04 | `i18n::t` | Template variable substitution `{{ var }}` |
| UNIT-F-05 | `i18n::tDynamic` | Country lookup; ENG/SCT/WAL special handling |
| UNIT-F-06 | `scripts/check-i18n.ts` | Asserts `en.ts`/`de.ts`/`fr.ts` flatten to the same key set (already wired as `bun run i18n:check`) |
| UNIT-F-07 | `store::setState` reducers | Each documented mutation produces expected `LauncherState` |
| UNIT-F-08 | `lib/dispatchAction::dispatchAction` gating order | Mock state for each gating branch (idle, locked, easter-egg, close-confirm, in-game menu sub-views, in-game idle prompt, konami, pre-launch countdown, settings/media views). Includes the new `home` → cancel branch for the close-confirm dialog |
| UNIT-F-09 | `KB_TO_ACTION` map | Every documented mapping; lowercase a/b excluded |
| UNIT-F-10 | Konami sequence FSM | Correct partial-match reset and full-match emission |
| UNIT-F-11 | `lib/eventBus` | Type-safe `dispatch` / `subscribe` for `panel_input` and `playing_subview_input`; multiple subscribers all receive; cleanup unsubscribes |
| UNIT-F-12 | `settingsEvents` | Single-active-handler registration; dispatch with no handler is a no-op; `setSettingsInitialSubView` is a one-shot consumed on read |
| UNIT-F-13 | `hooks/useIdleController` | Tick interval honours `idleTimeoutSecs`; respects `postLaunchGraceSecs`; resets `lastInputAt` on input; pause game on prompt; resume on "Return to game" |
| UNIT-F-14 | `hooks/usePlaytime` | `formatPlaytime`-style helpers; 1 Hz refresh updates `nowMs` |
| UNIT-F-15 | `components/PlayingView::formatDuration` | `<60s` → `t('playing.durationLessThanMin')`; minutes-only; hours-only; hours + minutes |
| UNIT-F-16 | `components/SettingsMenu::LicensesView` | Renders empty-section placeholder when a category has zero rows; renders anchors only when `url` is non-empty; column headers come from `t('licenses.headerAsset' \| 'headerPackage' \| 'headerCrate' \| ...)` |

### 11.3 Integration

| ID | Layer | Case |
|---|---|---|
| INT-01 | Rust↔Tauri commands | `invoke('get_games')` returns parsed config; bad config surfaces `LauncherError` |
| INT-02 | MQTT broker harness | Drive every action; assert state publish stream |
| INT-03 | Game lifecycle (executable nop) | `launch_game` → `game_started` → SIGSTOP/SIGCONT → kill → `game_stopped` with exit code |
| INT-04 | Game lifecycle (proton mock) | Replace `proton` with a script that prints args + sleeps; assert env vars + cwd |
| INT-05 | Pcsx2/Duckstation iso-scan | Mock binary that prints isoPath in cmdline; verify scanner finds PID after re-fork |
| INT-06 | Steam reaper detection | Mock `xdg-open` + a `/proc` fixture with `AppId=NNNN` cmdline | 
| INT-07 | `game-asset://` AND `app-asset://` URIs | End-to-end fetch of fixture image at `games/<id>/cover.jpg` and `logo.png` at appdata root; 403 for `..` traversal; 404 for missing |
| INT-08 | Settings → set_volume → get_volume | Round trip via mocked `pactl`; non-zero exit returns typed error |
| INT-09 | i18n switch | Change `localStorage.lang`, call `setLocale`, assert `t('key')` returns the new locale's value AND `get_help_content` re-fetches the corresponding `help-<locale>.md` |
| INT-10 | Idle activation | Fast-forward time, assert overlay enters view; assert input dismiss exits |
| INT-11 | Multi-lingual help fallback | `<app-data>/help.md` only → switching to `de`/`fr` still shows English content; drop in `help-de.md` → next fetch returns German content; delete it → falls back again |
| INT-12 | Graceful shutdown | Trigger `RunEvent::ExitRequested` (via the Tauri close button or `app_handle.exit()`); `AppState.shutdown` flips `true`; controller polling thread observes within ≤8 ms and returns; foreground-enforcer thread exits at next 5 s wake |
| INT-13 | Vibration toggle persistence | Toggle off → restart launcher → still off; `localStorage.vibration` round-trips with backend `get_vibration_enabled` / `set_vibration_enabled` |

---

## 12. Performance & stability

| ID | Case | Target | Severity |
|---|---|---|---|
| PERF-01 | Idle CPU when on main view | <3% of one core on staging cabinet | P1 |
| PERF-02 | Idle RAM after 1h on main view | <500 MB RSS, no growth >10 MB/h | P1 |
| PERF-03 | 24-hour soak on main view (cabinet env) | No crashes; no leaked file descriptors (`ls /proc/<pid>/fd | wc -l` stable); no zombie children | P1 |
| PERF-04 | Noisy game emitting 10k log lines/sec for 10 min | Renderer RSS stable; log events emit but UI doesn't render every line | P2 |
| PERF-05 | Carousel scroll at 60 fps with 100+ games | Frame time <16.6 ms (use Chromium DevTools Performance) | P2 |
| PERF-06 | Background crossfade at 60 fps | Frame time stable | P2 |
| PERF-07 | Image preload completes within 5 s for 100 games at avg 500 KB cover | Time-bounded; no main-thread block | P2 |
| PERF-08 | Controller polling (8 ms) doesn't pin a core | <10% of one core when sticks active | P1 |
| PERF-09 | Input → action latency (key press → game launch invocation) | <50 ms median, <100 ms p99 | P1 |
| PERF-10 | MQTT publish latency on input | <100 ms p99 between input and `state` publish | P2 |
| PERF-11 | Game start → `game_started` event emit | <500 ms median for executable launcher | P2 |
| PERF-12 | Game exit → launcher refocus | <1 s p99 across all compositors | P1 |
| PERF-13 | Repeated launch/quit (50 cycles, executable launcher) | No state-machine corruption; status returns to Menu each time | P1 |
| PERF-14 | MQTT broker bouncing every 30 s for 1 hour | App stable; reconnect without descriptor leak | P2 |
| PERF-15 | 4 controllers active for 1h | gilrs thread CPU stable; no event queue overflow | P2 |
| PERF-16 | Idle slideshow running for 12h | No memory growth from repeated `<img>` swaps; deck reshuffles cleanly without retaining detached DOM nodes | P1 |

---

## 13. Hardware & environment

### 13.1 Controllers

Test each on §9.1 minimum (INPUT-01, INPUT-03, INPUT-08):

| Pad | Notes |
|---|---|
| Xbox One (USB) | Reference; Mode reported only if `xpadneo` installed |
| Xbox One (Bluetooth) | Pairing flow; reconnect after sleep |
| Xbox 360 (xpad) | Mode unreported by stock kernel |
| PS4 DualShock 4 (USB + BT) | DPad as buttons vs. axes - verify gilrs maps to DPad buttons |
| PS5 DualSense | Same |
| 8BitDo Pro 2 (Xinput / Switch / Mac modes) | Mode switch by combo; verify SDL mappings work |
| Generic arcade encoder (e.g. Brook UFB, Zero Delay) | DPad-only; A/B/X/Y as buttons; no analog |
| Steam Controller | Touchpads, gyro - likely filtered as non-SDL? Document |
| Nintendo Switch Pro | Button A/B swap relative to Xbox layout - assert `gilrs::Button::South` still means bottom button |

### 13.2 Distros / kernels

| Distro | Reason |
|---|---|
| Arch (current Hyprland) | Primary cabinet target |
| Arch with `xpadneo-dkms` | Guide-button reporting |
| Ubuntu 24.04 LTS | Mainstream stability |
| Fedora 40+ | KWin/KDE Plasma 6 |
| NixOS | Reproducible-build sanity |

### 13.3 GPU stacks

| Stack | Notes |
|---|---|
| Intel iGPU + Mesa | DMABuf renderer issue motivates `WEBKIT_DISABLE_DMABUF_RENDERER=1` |
| AMD GPU + Mesa | Same |
| NVIDIA proprietary | Wayland support varies; test fullscreen + cursor hide |
| NVIDIA open kernel module | Newer; sanity test |

### 13.4 Auto-start

| ID | Case | Expected | Severity |
|---|---|---|---|
| ENV-01 | systemd user unit launches at login | App reaches main view within 10 s | P1 |
| ENV-02 | `WEBKIT_DISABLE_DMABUF_RENDERER=1` set in unit `Environment=` | Window renders | P0 |
| ENV-03 | Restart loop: kill -9 the launcher → systemd respawns | Comes back; no data corruption (`playtime.json`, `config.yaml`) | P1 |
| ENV-04 | Crash mid-write of playtime | Atomic rename guarantees previous file intact | P1 |

---

## 14. Security & data integrity

| ID | Case | Expected | Severity |
|---|---|---|---|
| SEC-01 | `game-asset://` and `app-asset://` path traversal (`..%2F..%2Fetc/passwd`, leading `/`, NUL byte, absolute path) | Rejected at the URI handler with 400 / 403 *before* the path is built; never reaches `fs::read` | P0 |
| SEC-02 | `game-asset://` / `app-asset://` resolving to a symlink whose target is outside the appdata sandbox | After canonicalisation the resolved path no longer `starts_with(base)`; handler returns 403 | P0 |
| SEC-02a | `app-asset://logo.png` (no path component, just authority) | Resolves under `<app-data>/logo.png` (the bare-asset case is allowed) | P1 |
| SEC-03 | Markdown rendering of `help.md`, per-game `helpMd`, `game.description`, and licenses (when added back as Markdown) | All routed through `lib/markdown::renderMarkdown` which strips `<script>`/`<iframe>`/`<object>`/`<style>` and removes `on*` event-handler attributes plus unsafe URI schemes on `href`/`src` | P1 |
| SEC-04 | MQTT broker on hostile network | No remote-code-execution path via action handler - verify no `eval`-equivalents; `launch_game` only accepts known game IDs (no path execution) | P0 |
| SEC-05 | MQTT auth credentials in config | Stored in plaintext (acceptable for kiosk); assert not logged at info level | P2 |
| SEC-06 | `pactl`, `systemctl`, and `kill` invocation argument shape | No user-controlled strings interpolated into argv (PIDs and the static `--`/signal flags only); literal arguments only | P1 |
| SEC-07 | Game `path` / `args` from config | These ARE user-controlled (config) but config is local - document as expected admin-only | P3 |
| SEC-08 | Idle slideshow image URLs | Loaded only as `<img src>` (no iframes, no script execution); arbitrary URLs cannot inject new origins | P1 |
| SEC-09 | Config file read permission (e.g. mode 600) | App still loads (no over-restrictive permission check) | P3 |
| SEC-10 | Tauri CSP (`tauri.conf.json::app.security.csp`) | `script-src` does NOT contain `'unsafe-eval'`; `default-src` is `'self' tauri:` only (no permissive `https:`/`data:`/`blob:`); attempting `eval('1')` in WebView console fails | P1 |
| SEC-11 | Help / licenses files contain `<script>alert(1)</script>` | Sanitiser strips the script tag; `alert` never fires | P0 |
| SEC-12 | Help file link with `javascript:alert(1)` href | `href` attribute cleared by sanitiser; clicking the (now anchor-less) text is a no-op | P0 |
| SEC-13 | `get_help_content` called with `locale = "../etc/passwd"` from the WebView | Locale normaliser rejects (non-two-letter-ASCII); falls back to `help.md`; no file outside appdata is read | P0 |
| SEC-14 | `app-asset://config.yaml` / `app-asset://playtime.json` / a log file requested through either asset scheme | Extension allowlist refuses non-media files with 403; only `png`/`jpg`/`jpeg`/`gif`/`webp`/`avif`/`bmp`/`svg` are served | P0 |

---

## 15. Internationalization

| ID | Case | Expected | Severity |
|---|---|---|---|
| I18N-01 | All three locales (`en`, `de`, `fr`) have keys for every `t()` call | `bun run i18n:check` exits 0 - passes asserts in `scripts/check-i18n.ts` that the flattened key sets of `en.ts`, `de.ts`, `fr.ts` are identical | P1 |
| I18N-02 | Country dictionaries cover every game's `country` field | `bun run i18n:countries` regenerated after adding new countries | P1 |
| I18N-03 | Switching locale at runtime updates: title, BottomBar hints, CenterPanel labels, Settings, in-game menu, help content (via `createEffect` over `locale()` in `App.tsx`) | All update without restart | P1 |
| I18N-04 | Long German strings (compound words) | Layout doesn't break BottomBar / Settings rows | P2 |
| I18N-05 | French accented chars | Render correctly; no mojibake | P1 |
| I18N-06 | Licenses table column headers in each locale | Pulled from `t('licenses.headerAsset'/'headerPackage'/'headerCrate'/'headerAuthor'/'headerVersion'/'headerLicense')`; section titles from `licenses.sectionAssets`/`sectionJs`/`sectionRust` | P1 |
| I18N-07 | RTL languages (none currently) | If added, test layout flip | P3 |

---

## 16. Lock & only-game modes

| ID | Case | Expected | Severity |
|---|---|---|---|
| LOCK-01 | MQTT `lock` while on main view | `LockOverlay` covers everything; input ignored except… document any escape hatch (none?) | P0 |
| LOCK-02 | MQTT `lock` while game running | Lock applies to launcher; game continues | P1 |
| LOCK-03 | MQTT `lock` while in Settings | Settings closes (or stays under overlay); document | P1 |
| LOCK-04 | Second `lock` action toggles off | Overlay removed | P0 |
| LOCK-05 | `lock_changed` event delivered to frontend | Store updates within one frame | P1 |
| LOCK-06 | only_game `gameId` valid | Carousel filtered; tabs hidden; toggling other game switches the filter | P1 |
| LOCK-07 | only_game `gameId` invalid | Documented (ignore? error? all hidden?) | P2 |
| LOCK-08 | only_game with same id twice | Mode toggles off | P1 |
| LOCK-09 | only_game while locked | Both states coexist; unlocking shows filtered carousel | P2 |

---

## 17. Easter eggs

| ID | Case | Expected | Severity |
|---|---|---|---|
| EGG-01 | Konami sequence enters easter-egg view | 3D model loads centered on a black overlay | P3 |
| EGG-02 | Any input dismisses | View returns to main; Three.js renderer disposed | P3 |
| EGG-03 | Konami while game running | Documented - likely suppressed (game has focus); test the path through `App.dispatchAction` | P3 |
| EGG-04 | Left or right stick input | Model rotates in yaw (X axis) and pitch (Y axis); deadzone applied | P3 |
| EGG-05 | MQTT `cmd/easter_egg` published | Overlay opens as if Konami was entered | P3 |

---

## 18. Regression & release gates

Before any release tag (per `CLAUDE.md` update checklist):

- [ ] BOOT-01..BOOT-24 pass
- [ ] LAUNCH-01, LAUNCH-08, LAUNCH-10, LAUNCH-30, LAUNCH-40, LAUNCH-50, LAUNCH-78 (one of each launcher type plus the new validation / mutex tests) pass on staging cabinet
- [ ] RT-01..RT-15 + RT-20..RT-26 + RT-35 pass
- [ ] MQTT-01, MQTT-20..MQTT-25, MQTT-40..MQTT-53 pass against canned broker (incl. new lock-category / clear-only-game / easter-egg / slideshow actions)
- [ ] WIN-01..WIN-04 pass on at least Hyprland + KDE + Sway
- [ ] SETT-26..SETT-31 (multi-lingual help) pass
- [ ] SETT-41..SETT-46 (licenses JSON rendering) pass
- [ ] SETT-68..SETT-73 (vibration toggle + system-action status checks) pass
- [ ] SEC-01..SEC-14 pass (path-traversal, markdown sanitiser, CSP, asset-scheme allowlist)
- [ ] PERF-01..PERF-03, PERF-12, PERF-13 pass
- [ ] `bun run lint` clean
- [ ] `bun run typecheck` clean
- [ ] `bun run i18n:check` clean
- [ ] `cargo clippy --all-targets -- -D warnings` clean
- [ ] `cargo fmt --check` clean
- [ ] `cargo test --workspace` green
- [ ] `bun run test:unit` green
- [ ] `bun run licenses` produces a fresh `src-tauri/licenses.json` (CI's `tauri:build` does this automatically)
- [ ] `config.yaml.example` matches code (every field present + commented)
- [ ] `README.md`, `docs/*` match changed behavior
- [ ] `package.json`, `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json` versions match the release tag
- [ ] `src/types/index.ts` matches `src-tauri/src/types.rs` (incl. `LicensesData` schema vs. `scripts/generate-licenses.ts` output)
- [ ] `CHANGELOG.md` has a section for the release with Added / Changed / Fixed / Security

---

## 19. Coverage targets

| Layer | Target |
|---|---|
| Rust pure logic (`config`, `controller` mappings, `playtime`, `game_process` helpers, `mqtt` parsing, `window_utils` detection) | 85% line, 100% of public API exercised |
| Rust integration (Tauri commands) | Every command has at least one happy-path + one error-path test |
| Frontend pure logic (`lib/media`, `i18n`, store reducers, `KB_TO_ACTION`, Konami FSM) | 90% line |
| Frontend components | Smoke render + key interaction per component (no visual regression required v0.1) |
| E2E | One full happy-path session (boot → select → launch → in-game menu → close → quit) on Hyprland and KDE |

---

## 20. Known gaps / out-of-scope

- **Visual regression / snapshot UI tests** - deferred until design stabilizes.
- **Profiles UI** (`enableProfiles`) - feature is placeholder; no test coverage planned.
- **macOS / Windows** - not supported; no tests.
- **Localization to RTL languages** - not in scope.
- **Accessibility (screen reader)** - kiosk app; not in scope.

---

## Appendix A - feature-to-test traceability

| Feature | Primary test areas |
|---|---|
| Config loading & defaults | §1 |
| Game carousel & navigation | §2.1, §9 |
| Center panel rendering | §2.2 |
| Background / BottomBar / TopNotch | §2.3 |
| Steam launcher | §3.1 |
| Executable launcher | §3.2 |
| PCSX2 / DuckStation launchers | §3.3, §3.4 |
| Proton launcher | §3.5 |
| Pre-launch countdown + cancel | §3.6 |
| Pause/resume via SIGSTOP/SIGCONT | §4.3 |
| In-game menu & close-confirm | §4.1, §4.2 |
| Force-stop after 30 s | §4.2 |
| MQTT state publish | §5.2 |
| MQTT action handlers | §5.3 |
| Settings menu | §6 |
| Help / About / Licenses | §6.2, §6.3 |
| Volume control (pactl) | §6.4 |
| Restart / Restart launcher / Shutdown | §6.5 |
| Media overlay (screenshots) | §7 |
| Idle / screensaver | §8 |
| Controller mapping (gilrs) | §9.1 |
| Keyboard mapping | §9.2 |
| Konami easter egg | §9.3, §17 |
| Input gating order | §9.4 |
| Compositor focus (Hyprland/Sway/KDE/X11) | §10 |
| `WEBKIT_DISABLE_DMABUF_RENDERER` quirk | §10.3 |
| `game-asset://` and `app-asset://` URI schemes | §11.1 (UNIT-R-04 / UNIT-R-04a), §11.3 (INT-07), §14 (SEC-01/02/02a) |
| Playtime tracking | §3.6 (LAUNCH-77), §11.1 (UNIT-R-10/11) |
| i18n + country flags + parity check | §15 |
| Multi-lingual `help.md` (`help-<locale>.md` fallback) | §6.2 (SETT-26..SETT-31), §11.3 (INT-11), §14 (SEC-13) |
| Licenses JSON + localised tables | §6.3 (SETT-41..SETT-46), §11.2 (UNIT-F-16) |
| Markdown sanitiser (`lib/markdown::renderMarkdown`) | §11.2 (UNIT-F-02), §14 (SEC-03/11/12) |
| Vibration toggle (config + Settings + suppression flag) | §6.4 (SETT-70..SETT-73) |
| In-game menu visibility flags | §4.2a (RT-20..RT-26) |
| Graceful thread shutdown | §11.3 (INT-12) |
| Tauri CSP | §14 (SEC-10) |
| Lock overlay | §16 |
| only_game mode | §16 |
| Easter egg | §17 |
| Performance & soak | §12 |
| Hardware compatibility | §13 |
| Auto-start / systemd | §13.4 |
| Security boundaries | §14 |
