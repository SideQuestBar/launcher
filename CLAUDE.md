# CLAUDE.md - SideLauncher

Developer instructions for working with this codebase.

---

## Project overview

SideLauncher is a full-screen game launcher for arcade cabinets and kiosk setups. It is a **Tauri** desktop application: the frontend is **SolidJS** (not React) compiled to a WebView, and the backend is **Rust**.

- Version: 1.2.0
- Package manager: **Bun** (not npm or yarn - do not use `npm install`)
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
bun run lint               # Biome over src/, scripts/ and cli/
bun run lint:fix           # same, applying fixes
bun run typecheck          # bun check for the frontend (+ vite config) and for cli
bun run i18n:check         # locale key + placeholder parity (@lingual/i18n-check)
cargo fmt                  # format Rust
cargo clippy --all-targets -- -D warnings  # lint Rust (no warnings)
```

Run tests:
```bash
cd src-tauri && cargo test --workspace          # Rust unit + integration (~7 s)
bun run test:unit                                # Vitest (SolidJS, happy-dom) (~1 s)
bun run test:cli                             # bun:test suite of the side-launcher-cli CLI (~3 s)
bun run test:coverage                            # Vitest with v8 coverage report
```

The two automated layers are Rust (`cargo test`) and the Vitest frontend suite (unit + SolidJS component tests). Full-session smoke (boot → select → launch → in-game menu → close → quit) is a manual release-gate check; the automated E2E suite has been retired. The case IDs in test comments (`UNIT-R-*`, `UNIT-F-*`, `INT-*`, `LAUNCH-*`, etc.) map to an internally maintained test plan.

---

## Tech stack

| Layer | Technology |
|---|---|
| Frontend framework | SolidJS (reactive signals, not React/hooks) |
| Frontend build | Vite + vite-plugin-solid |
| Styling | CSS Modules |
| Desktop shell | Tauri 2 |
| Rust async | Tauri's built-in async runtime |
| Gamepad input | gilrs |
| MQTT | rumqttc |
| Config | serde_norway (maintained fork of `serde_yaml`) |
| Linter (TS) | Biome |
| Package manager | Bun |

---

## Key file locations

### Frontend (`src/`)

| File / dir | Purpose |
|---|---|
| `src/App.tsx` | Root component: Tauri event listeners, top-level UI, app init |
| `src/index.tsx` | Vite entry point - mounts `App.tsx` under `#root` |
| `src/store/index.tsx` | Single reactive state store (`LauncherState`); all UI state lives here |
| `src/types/index.ts` | TypeScript types (mirrors Rust types in `src-tauri/src/types.rs`) |
| `src/components/` | One component + one CSS Module per file |
| `src/hooks/` | Reactive hooks (controller count, game lifecycle, help content, idle controller, MQTT listeners, playtime, player) |
| `src/lib/launchTiles.ts` | The launch-options picker's tiles: one per option, a personal-save option in front of the others for a signed-in player: one save per game (hidden from guests unless the game has nothing else to start, then one sign-in tile; hidden without `personalSaves`); `signInFirst` marks a guest's tile whose option asks for a player (`signIn: required / suggested`) |
| `src/hooks/usePlayer.ts` | Signed-in player: initial `get_player_state`, `player_changed` listener, inactivity sign-out timer, `toggleFavorite` / `signOutPlayer` / `showPlayerNotice` |
| `src/lib/leaderboard.ts` | Pure rules of the platform leaderboard panel: `leaderboardToShow` (the focused picker option's, else the game's first option with a `leaderboard`), `cyclePeriod` (LB / RB in the picker), `formatScore` / `formatTime` (`time` scores are milliseconds) |
| `src/lib/progress.ts` | What becomes of a player's progress with a launch option (`progressFate`: their account, a shared save, lost; mirrors `memory_cards::prepare_launch`) and "Saved today, 21:34" |
| `src/lib/playstation.ts` | Which PlayStation button is which on an Xbox controller, and whether the running game needs to know (`playStationConsole`: PCSX2 / DuckStation options, and `executable` challenges of such a game) |
| `src/components/InGameMenu.tsx` | The in-game menu, mounted by `PlayingView` while it is open: what was started (`StartedOption` from `game_started`), the entries and the player's times on the left; tabs on the right (Controls & help first, Leaderboard, About game), switched over the `playing_tab` event channel and scrolled over `playing_scroll` |
| `src/hooks/useLeaderboardPage.ts` | One page of a platform leaderboard for `LeaderboardPanel` and the in-game menu: `get_leaderboard` debounced (250 ms) and cached (30 s, cleared on mount and by player), a failed fetch retried after 30 s |
| `src/components/LeaderboardPanel.tsx` | The platform leaderboard in CenterPanel's right column, above the QR code; the periods take turns (8 s, timed by the progress bar's CSS animation: `animationend` shows the next one, paused while covered); a right stick press (`rs`) or LB / RB in the picker switch the period over the `leaderboard_input` event channel; hidden without player sign-in or when the platform can't be reached |
| `src/lib/player.ts` | Pure player rules: `shouldSignOutForIdle`, sign-out notice keys, avatar initials |
| `src/components/AccountPanel.tsx` | View-button panel, two columns: QR sign-in (start / poll / renew the login) next to what signing in is good for, or the signed-in player with sign-out next to their play stats (`PlayerStats` from `GET /player`). Opened before a launch (`state.signInToLaunch`, from `activateLaunchTile` in `dispatchAction.ts`) it says why, starts the game once signed in (`startSignInLaunch`), and offers X to play as a guest for `signIn: suggested` |
| `src/lib/country.ts` | `resolveCountry` - country code → localised name + flag |
| `src/lib/dispatchAction.ts` | Central controller-action router (where new button mappings are handled) |
| `src/lib/eventBus.ts` | Tiny in-process pub/sub used by hooks to talk to components |
| `src/lib/uiActivity.ts` | `describeActivity` - what is on screen, in one line, for the backend's crash report. Never names the player |
| `src/lib/usage.ts` | Usage counters for the operator's statistics (remote management): `USAGE_COUNTERS` is the list, `countUsage(kind, dim?)` / `countGame(kind, game)` add one, and the sums go to the backend every 10 s (`usage_count`). **How often, never who**: no player id or name, nothing typed, no time or order of their own; previews aren't counted. Counting can't throw or wait. Off under Vitest unless a test calls `configureUsage`. A new counter also goes into the platform's list (`shared/utils/station-usage.ts` in the web repo), which ignores what it doesn't know |
| `src/lib/visits.ts`, `src/lib/signInFunnel.ts` | Pure trackers behind some of those counters: a visit (first input after the slideshow until it comes back: inputs used, played or left, seconds in the menus) and the steps of one opening of the sign-in panel |
| `src/lib/log.ts` | Frontend logging facade - wraps `@tauri-apps/plugin-log` so SolidJS code writes to the same file as the Rust backend. Falls back to `console.*` in unit tests (no Tauri shell). Prefer `log.info()` / `logError(prefix, err)` over `console.*` in new code. |
| `src/lib/markdown.ts` | `renderMarkdown` - sandboxed wrapper around `marked.parse` (strips script tags, `on*` attrs, unsafe schemes). With `{ gameId }` (a game's `help.md`) images may only be package-relative and are rewritten to `game-asset://games/<id>/…` |
| `src/lib/packagePath.ts` | `packageImagePath` - the help.md image rule (relative, no `..`, svg/jpg/png/gif/webp); DOM-free so `cli/src/lib/package.ts` imports it too |
| `src/lib/media.ts` | Thin media URL helper (`ClassifiedMedia`, `classifyMedia`). Currently image-only; kept as a wrapper so future video support can re-introduce classification without churning call sites. |
| `src/lib/formatDuration.ts` | Playtime seconds → localised "Xh Ym played" strings |
| `src/i18n/` | `locales/{en,de,fr}.json` UI dictionaries + `countries-*.ts` per-locale tables + the `t` / `tDynamic` runtime in `index.ts` |
| `src/settingsEvents.ts`, `src/panelEvents.ts` | Custom event dispatchers for menu / panel input routing |
| `src/App.css` | CSS custom properties: colours, z-indices, heights, transitions |

### Backend (`src-tauri/src/`)

| File | Purpose |
|---|---|
| `main.rs` | Thin binary entry point - calls `lib::run()` |
| `lib.rs` | App setup, plugin registration (single-instance, log, navigation guard, autostart, updater), `AppState` init, thread spawning, `game-asset://` / `app-asset://` URI scheme handlers |
| `commands.rs` | All `#[tauri::command]` handlers (called from frontend via `invoke()`) |
| `config/mod.rs`, `config/types.rs` | Config loader (`load_config`, `ensure_config`, `games_dir`, early-boot `read_early_peek` / `early_app_data_dir` peeks) + the serde structs (incl. `CategoryConfig`, `MqttTlsConfig`, `UpdaterConfig`, `AutostartConfig`). |
| `games.rs` | Game-package loader: scans `games/<id>/manifest.yaml` next to the loaded config, auto-detects `cover`/`background`/`logo`/`screenshots/<n>`/`launch/<n>` images, `help.md` and `controllerLayout`, resolves launcher paths (incl. `memoryCards`) into the package (absolute, `~`, `..` and out-of-package symlinks are load errors), turns a `personal-save` entry into a copy of the first PCSX2 / DuckStation option (`LaunchOption.personalSave`), and resolves categories (`{id?, label, games}`) against the installed packages. Source of truth for the format in `docs/game-packages.md`. |
| `library.rs` | `LibraryStore` (`AppState.library`): the loaded games and categories, reloadable while the launcher runs. `reload()` scans `games/` again against the configured categories or the applied deployment (`set_deployment`), and calls its listeners only when something changed: `library_changed` to the frontend (which refetches and calls the store's `reloadData`, keeping the selection), MQTT discovery, remote status / personal games. Read it with `snapshot()`, never keep a copy of the games |
| `library_watch.rs` | `library-watch` thread: inotify on `games/`, each package folder and its `screenshots/` / `launch/` folders (not whole trees); only what the loader reads counts (`relevant`), hidden entries never. Reloads once the folder is still for 1.5 s |
| `memory_cards/mod.rs` | Which memory cards a PCSX2 / DuckStation launch gets - shared (default), preset (`memoryCards` folder, copied to `<appdata>/memory-cards/preset/` per launch) or personal (`personal-save`, via `remote/saves.rs`): `cards_of`, the `prepare_launch` / `launch_failed` / `on_session_end` hooks, and `MemoryCards`, which points the emulator's card folder (`[Folders] MemoryCards` / `[MemoryCards] Directory` in `runners.*.settingsIni`) and restores it from `emulator-guest.json` |
| `memory_cards/ini.rs` | Read / set / remove one key of an emulator INI file, leaving the rest untouched |
| `save_files.rs` | Saved progression (`saves` in the manifest): the gitignore-like include rules, the save folder per launch option (`~`, package, `{memoryCards}`, `{prefix}`), scanning and the places rules never reach. Mirrored (syntax only) in `cli/src/lib/saveRules.ts` and the web repo's `shared/utils/save-rules.ts` |
| `logging.rs` | CLI parsing (`--log-level`, `--log-file`) and `tauri-plugin-log` builder configuration - backend + frontend logs share one stderr+file pipeline. `log_files()` lists the files it wrote that retention keeps |
| `updater.rs` | The launcher's own updates (`LauncherUpdates` in `AppState`): channel-aware endpoint selection (`stable`/`prerelease`), the boot-time check-and-install task (dev and release builds; gated by `updater.enabled` only) and the ones asked for over MQTT (`cmd/check_launcher_update`, `cmd/launcher_update`: never gated by `updater.enabled`, never restart). One job at a time (`Report::begin`); what it found, the download's progress and the version waiting for a restart go into the status report (`launcherUpdate`) |
| `system_updates/mod.rs` | Updates of the operating system (`systemUpdates:`): the `system-updates` thread checks, downloads and reboots to install, on demand (`request_install`, MQTT `cmd/system_update`) or once per time window (`window_start`), never during a game. Everything it touches goes through the `Machine` trait (`Station` is the real one), so `tests.rs` drives the schedule with a fake clock. It has no privileges: root's part is `scripts/system-updates.sh`, whose state file (`/var/lib/sidelauncher/system-update.state`) says how a run went - not `systemctl`'s exit code, since the reboot cancels its own job. A failure is logged at error level on purpose: that makes it an incident |
| `system_updates/check.rs` | The unprivileged check: `checkupdates`, `apt-get -s` and `dnf repoquery` on metadata of our own in `<appdata>/cache/system-updates/` |
| `autostart.rs` | Reconciles the XDG `.desktop` autostart entry with `autostart.enabled` on every launcher boot |
| `types.rs` | Rust structs and Tauri event payload types |
| `game_process/mod.rs` | `GameProcessManager`: start/stop/pause/resume + signal helpers |
| `game_process/launchers.rs` | Per-variant launch routines (Steam, Executable, Proton, PCSX2, DuckStation) |
| `launch.rs` | Starting a game: `start`, shared by `launch_game` and MQTT, and `restart` for a `restartable` launch option (in-game menu → `restart_game`). `GameProcessManager` remembers the running game's `LaunchRequest`; `restart()` closes the game and the thread that watched it launches it again (`after_session`) once its saves are put away and none of its processes is left. `restarting` keeps other launches and package changes out in between; `stop()` calls a restart off. `game_stopped` says `restarting`, then `game_started` or `game_restart_failed` follows. All tries are one session for the platform (`SessionTracker::carry_over`) |
| `proc.rs` | `/proc` scanning (PID lookup by cmdline, process tree walks) |
| `steam.rs` | Steam appmanifest discovery |
| `playtime.rs` | Per-game lifetime totals, persisted JSON, atomic + fsynced writes |
| `effects.rs` | `ActionEffects` trait - destructive system actions (restart/reboot/shutdown) shared by the MQTT dispatcher and the Settings-menu commands |
| `webview_watchdog.rs` | `webview-watchdog` thread: restarts the launcher when the page's web process ends (WebKit `web-process-terminated`) or the page stops sending `ui_heartbeat` (every 5 s from `App.tsx`) for 90 s; never while a game runs, at most 3 times in 30 minutes. Each one is logged with a crash report. Also restarts it during the slideshow once the web process has leaked 20 000 files (NVIDIA 580 with WebKitGTK before 2.54.4) |
| `webview_report.rs` | The crash report of the page's web process. `Recorder` measures it every 15 s (memory, open files by kind, memory maps, threads, CPU, GPU memory) and describes its last minutes with what was on screen (`ui_heartbeat`'s `activity`, from `src/lib/uiActivity.ts`) and the end of the log. `follow_up` runs in the next launcher (`<appdata>/webview-crash.json`): signal, stack trace and driver messages from the system journal, as a second error. Never reads `COREDUMP_ENVIRON` |
| `audio.rs` | Default-sink volume control via `pactl` (PulseAudio / PipeWire) |
| `util.rs` | `lock_or_recover` (poison-recovering mutex lock), `signal_pid` / `signal_pgid` (direct `kill(2)`), `run_with_timeout` (bounded wait on helper binaries) |
| `controller.rs` | gilrs gamepad polling loop (8ms), button/axis mapping, event emit |
| `mqtt/mod.rs` | MQTT client setup + reconnect loop |
| `mqtt/actions.rs` | Inbound action handlers (launch, lock, system shutdown, …) |
| `mqtt/discovery.rs` | Home Assistant MQTT-Discovery payload builder |
| `mqtt/state.rs` | Outbound launcher-state publisher |
| `mqtt/topics.rs` | Topic-string builder |
| `mqtt_state.rs` | `SharedLauncherState` - cross-thread state for MQTT and controller |
| `remote/mod.rs` | Opt-in remote management (`remote:` config): `boot` (apply before `load_library`, no-op when disabled), the runtime apply of what a sync staged (`apply_staged`: right away, or every 10 s until the game being played ends, then `LibraryStore::reload`), `effective_categories`, the `Remote` thread (sync schedule, status reports, session uploads) and the `on_launch` / `on_session_end` / `on_controller_count` / `request_screenshot` hooks; starts the player features (`PlayerHooks`) with `remote.player.enabled`. `mark_previews` flags the deployment's `previews` (drafts admins try out, `<slug>.preview`): in no category, off MQTT, launchable only while `GET /player` names them for the signed-in player (the frontend's Preview tab), no sessions, no player saves. SideQuest-only (the web platform is not open source): contract `docs/station-protocol.md` and setup guide `docs/launcher-setup.md` live in the web platform repo (`../sidequest-launcher-web`); this repo only mentions the feature |
| `remote/client.rs` | Blocking reqwest client for the station protocol (bearer token, timeouts, `caCert`, Range-resumed blob downloads) |
| `remote/sync.rs` | Stages a deployment under `games/.remote-staging/` (reuse applied files, download, verify SHA-256) and writes `staged.json`. Without a new revision too, when `repair.rs` finds a folder that needs it. Refuses a deployment that would leave less than 1 GiB free |
| `remote/repair.rs` | Damaged package folders: which files of a managed package to put back (missing, empty, not executable any more; manifest and programs also when changed - any other changed file may be the game's own progress and stays), and folders without a manifest that have a deployed package's id, which are completed and managed from then on. `sync.rs` stages the files, `apply.rs` restores them one by one, so whatever else is in the folder stays. A file in a folder that can't be written to is only reported (`blocked`), and what was downloaded for a repair that failed is kept, so nothing is downloaded again at every sync |
| `remote/apply.rs` | Journaled swap of staged packages into `games/`, at boot and - from the remote thread (`Worker::apply_staged`) - while the launcher runs, inside `GameProcessManager::while_idle` (no game running or launching, launches held off) with no save mounted (`Saves::is_mounted`); never touches packages absent from `applied.json`, except to complete a folder without a manifest (`repair.rs`), and waits (also at boot) while a package it replaces or repairs holds the save files of a game that was cut off (`saves::files_in_package`). What guests saved inside a package goes along into its next version (`keep_station_saves`) |
| `remote/station_config.rs` | `config.yaml` edited on the platform: every sync fetches `GET /config` and, on a new revision, merges it into the loaded config file (`merge`: whole sections `mqtt` / `runners` / `ui` / `logging` / `controller` / `updater` / `autostart` / `systemUpdates`, plus `remote.*` except `enabled` / `url` / `token`; never `categories`; the local MQTT password stays unless the platform sets one), keeps `config.yaml.bak`, and reports the running config and revisions in the status report. Takes effect at the next launcher start, except `systemUpdates` (`offer` returns it, applied right away; a revision that changes nothing else counts as running) |
| `remote/sessions.rs` | Session tracker + durable JSONL outbox (`<appdata>/remote/sessions.jsonl`) |
| `remote/model.rs` | Wire / on-disk types, path sanitising, atomic JSON writes |
| `remote/outbox.rs` | `JsonlOutbox<T>` - durable fsynced JSONL queue (sessions, uploads); a record leaves only once the server accepted it |
| `remote/player.rs` | `remote.player`: QR login (`login_start` / `login_poll`), the player token (`<appdata>/remote/player.json`, 0600), `remote-player` heartbeat thread (`GET /player` every 60 s, favourites, sign-out on `player_session_ended`), favourites, launch hooks, screenshots, and `easter_egg_found` (the code entered on the station, never MQTT `cmd/easter_egg`), which the platform may give a medal for. Log players by id, never by name: the log files go to the platform (`remote/logs.rs`) and outlive their accounts |
| `remote/saves.rs` | The signed-in player's progress. Games with `saves`: their files are exchanged for the station's around a launch, as symbolic links to the station's copy (`prepare_files`, `Phase` on disk before every step, the station's files in `<appdata>/remote/guest-saves/`). Otherwise the memory cards per `personal-save` game (`players/<id>/saves/<game>/1/`; one save per game, slots 2 and 3 of launchers up to 1.1.4 are only tidied up): mount them through `MemoryCards` before a personal launch, queue changed cards at exit (`finish` tells the screen, `game_stopped.progressSaved`, and `player.rs::session_ended` asks the platform for `GET /player` right away and again once the upload is through); refuses a launch whose slot state is unknown. Copies are checked against the platform at every launch (`ensure_current`, downloads what is missing or outdated; nothing at sign-in) and deleted after 30 unused days (`sweep`), unless they hold progress the platform never got. Everything of a player whose data was deleted on the platform goes too (`forget_deleted_players`, `POST /forgotten-players`); both at start and daily, by `Worker::tidy_saves` in `remote/mod.rs`. Never overwrites cards the platform hasn't got: the mounted slot is recorded in `<appdata>/remote/mounted-save.json` (`recover()` at startup queues what a crash cut off), and a sync that finds a slot differing from its last synced files uploads it instead. `saves/common.rs`: common saves (`preset` + `keepProgress`, nobody's, one per game and preset on every station): the station's copy in `<appdata>/remote/common-saves/<game>/<encoded preset>/` is checked against `GET /common-saves/{slug}` before every launch (not while an upload is queued; offline → the copy or the package's preset), mounted like a guest's save files and queued as `PUT /common-saves/{slug}` when it changed; without remote management it stays on the station |
| `remote/uploads.rs` | Upload queue for screenshots, saves and what players did in the launcher (`uploads.jsonl` + content-addressed `upload-blobs/`), `remote-uploads` thread: `HEAD`/`PUT /uploads/{sha}` then `POST /screenshots` / `PUT /saves/{slug}` / `PUT /common-saves/{slug}` / `POST /player-events`. Without player sign-in the remote module runs a queue of its own for common saves (`Remote::saves`) |
| `remote/usage.rs` | Usage counters (`usage_count` from `src/lib/usage.ts`): sums per hour, counter and dimension in `<appdata>/remote/usage.json` (written at most once a minute, at once before a restart or shutdown from the menu), sent as they stand every 5 min by the `remote-usage` thread (`POST /usage`). Each hour has a random `epoch` and the platform keeps the largest sum per epoch, so sending again never counts twice; an hour is forgotten once it is over and delivered. Bounded (5000 counters, oldest hour first; 30 days). Never sees or sends who is signed in. Must not log at error level |
| `remote/metrics.rs` | `remote-metrics` thread: CPU, memory, disks, temperatures, GPU, network from `/proc` and `/sys`, plus the running game, every `remote.metricsIntervalSecs` → `POST /metrics` (not queued: a missed sample is dropped). Must stay cheap: no subprocess, nothing kept between samples |
| `remote/incidents.rs` | What went wrong, for the platform (`POST /incidents`, durable `incidents.jsonl`): failed launches (`on_launch_failed`), game exits that look like failures (`on_game_exit` → `classify_exit`: signal, non-zero code, closed within 10 s; never a launcher-requested stop) with the game's last output (`OutputTail`), and every `log::error!` / panic of the launcher (`log_target`, rate-limited; `log_error` for one with details: signal, duration, output lines). Code on that path must not log at error level |
| `remote/logs.rs` | MQTT `cmd/upload_logs`: the launcher's log files (`logging::log_files`, newest first, a file over 64 MiB from its last 64 MiB) uploaded through `HEAD`/`PUT /uploads/{sha}` (unchanged files skipped), then listed with `POST /logs`, on a `remote-logs` thread (`Remote::upload_logs`, one at a time). Must not log at error level |
| `remote/game_api.rs` | The SideQuest game API from the launcher's side: `launch_env` (in `remote/mod.rs`) asks `POST /game-token` (3 s timeout, never blocks a launch) and `game_env` builds the `SIDEQUEST_*` variables every launch type but Steam starts the game with (`SIDEQUEST_API_URL`, `SIDEQUEST_TOKEN`, `SIDEQUEST_USERNAME`, `SIDEQUEST_PLAYER_ID`, `SIDEQUEST_GAME_ID`, `SIDEQUEST_LAUNCH_OPTION`, `SIDEQUEST_LEADERBOARD`). The token is never logged. `get_leaderboard` (commands.rs) serves the panel through `Players::leaderboard` |
| `remote/screenshots.rs` | Runs `remote.player.screenshotCommand` (Spectacle by default) into a JPEG |
| `share_button.rs` | Reads the xpadneo "<controller> Keyboard" evdev device (Share = `KEY_F12`) as the screenshot button; only with player sign-in on. Print Screen arrives as `--screenshot` through the single-instance plugin |
| `thumbnails.rs` | Tile-sized copies of package images for `game-asset://…?thumb=<px>` (the carousel and launch tiles): made once with gdk-pixbuf, cached in `<appdata>/cache/thumbnails/`. Full-size covers decoded while a tile scrolls in drop frames |
| `toast.rs` | Short notifications over a running game (screenshot taken / sign in to take one, MQTT `cmd/notify`). Drawn by this same binary started with `--toast <json>` on X11 / XWayland as an override-redirect GTK popup: the only kind of window every WM stacks above a fullscreen game without focusing it. `show` replaces the toast on screen (the answer to something the player just did), `queue` waits until that one could be read (`cmd/notify`: an achievement and its medal come together). Its few strings are translated in the module (`ui.language`) |
| `browser.rs` | A web page full screen over the launcher (MQTT `cmd/open_url` / `cmd/close_url`): Firefox in kiosk mode with its own profile (`--no-remote`, so it is a child process that can be ended). Locks the launcher while open and the foreground loop keeps the browser in front |
| `window_utils.rs` | Window focus for the supported sessions: KDE Plasma (KWin scripting over `qdbus`) and X11 (`xdotool`). Other Wayland compositors are detected and logged as unsupported. |

### Config / docs

| File | Purpose |
|---|---|
| `config.yaml.example` | Canonical example of every config option - keep in sync with code |
| `src-tauri/help.md` | Default in-app help page (copied to config dir on first run). For a non-English `ui.language`, `help-<language>.md` in the appdata dir is preferred; lookup falls back to `help.md` if absent. |
| `games/<id>/` (runtime, gitignored) | One package per game - `manifest.yaml` + conventionally named images + optional `help.md`. Lives next to the loaded `config.yaml` (`./games` in dev with a repo-root `config.yaml`). |
| `docs/game-packages.md` | Developer-facing spec of the game package format (handed to studios). Keep in sync with `games.rs` and `cli/src/lib/package.ts`. |
| `cli/` | **side-launcher-cli**, the standalone package CLI (`new`, `steam`, `itch`, `check`, `pack`, `install`). Run from source with `bun run cli <command>`; `bun run cli:build` compiles Linux + Windows binaries with `Bun.build({ compile })`. Its validator (`src/lib/package.ts`) mirrors `games.rs` (errors = package skipped, warnings = logged); zips are read/written natively (`src/lib/zip.ts`, keeps Unix modes). Tests use `bun:test` (`bun run test:cli`). See `cli/README.md`. |
| `scripts/generate-licenses.ts` | `bun run licenses` - regenerates `src-tauri/licenses.json` (auto-runs from `prepare`). |
| `scripts/setup-machine.sh` | Interactive cabinet setup (distro check, dependencies, Steam/PCSX2/DuckStation, KDE Plasma kiosk settings, Share-button udev rule, autologin, `config.yaml`). Documented in `docs/machine-setup.md`; keep its package names, Plasma keys and `config.yaml` output in sync with the code. |
| `scripts/system-updates.sh` | The root side of `systemUpdates`: installs itself as three fixed systemd services plus a polkit rule for the kiosk user, and is what those services run (`download`, `apply`, `offline` in systemd's `system-update.target`). Unit names, state file and phases are mirrored in `system_updates/mod.rs`. Documented in `docs/system-updates.md`. |
| `scripts/vite-dev-assets.ts` | Vite dev-server plugin serving `game-asset://` / `app-asset://` content same-origin during `tauri dev`. |
| `src-tauri/licenses.json` | Generated by `bun run licenses` (auto-runs from the `prepare` lifecycle hook after `bun install`, and again before every `tauri:build`). Bundled via `include_str!` and rendered into a localised table at runtime. Gitignored - safe to delete. |
| `docs/` | Developer documentation (architecture, config, launchers, MQTT, etc.) |

---

## Coding conventions

- **SolidJS, not React**: use `createSignal`, `createMemo`, `createEffect`, `Show`, `For`. Do not use `useState`, `useEffect`, or JSX fragments (`<>`).
- **No unused imports**: TypeScript strict mode enforces `noUnusedLocals` and `noUnusedParameters`. Biome will flag unused imports.
- **CSS Modules**: all component styles go in a co-located `.module.css` file. No inline styles. No unused CSS classes.
- **State mutations**: use `setState` / `produce` from the store - never mutate `state` directly.
- **Rust error handling**: commands return `Result<T, LauncherError>` (a typed error serialized to the frontend as `{ kind, message }`). Use `.map_err(LauncherError::from)?` or a specific variant (e.g. `.map_err(|_| LauncherError::LockPoisoned)?`) for propagation.
- **No comments explaining what the code does**: only add a comment when the *why* is non-obvious.
- **i18n**: the UI language is fixed by `ui.language` in the config (no in-app language picker). Every user-facing string must live in `src/i18n/locales/en.json` (and matching keys added to `de.json` and `fr.json`). Import `t` or `tDynamic` from `../i18n` - never hardcode UI text in components. Template variables use `{{ placeholder }}` syntax (e.g. `"Launching {{ title }}…"`). Run `bun run i18n:check` (`@lingual/i18n-check`, i18next format) to assert key and `{{ placeholder }}` parity across the three locale files; CI runs it too. New country codes are added by hand to all three `countries-*.ts` tables.

---

## Commits

Commit every piece of work once it is done, without waiting to be asked. The message is a single-line conventional commit (`feat: …`, `fix: …`, `chore: …`): no body, and no `Co-Authored-By` trailer or any other attribution line.

---

## Testing - what to add when

Every behaviour change should land with tests in the layer that exercises the actual code path. Pick whichever applies; in many cases a Rust unit + a frontend unit cover the same feature from both sides.

| You're changing… | Add/update tests in… |
|---|---|
| A pure Rust function (config parsing, /proc walk, mqtt topic, playtime persist, controller axis math, locale validation, error JSON shape) | Inline `#[cfg(test)] mod tests` in the same module |
| A Rust function that needs `/proc`, real binaries, or disk I/O | `src-tauri/tests/*.rs` (integration). Use `tempfile::TempDir` for filesystem state; gate launcher-binary tests with `#[ignore]` and document the env var / install they need |
| A `#[tauri::command]` or anything touching `AppHandle` | Rust integration test in `src-tauri/tests/*.rs` for the backend behaviour; for the frontend side that invokes it, a co-located `*.test.ts(x)` that mocks `@tauri-apps/api/core`'s `invoke` |
| A SolidJS hook, the store, `dispatchAction`, `lib/markdown`, `lib/country`, `i18n` runtime, `eventBus` | Co-located `*.test.ts(x)` in `src/`, run via `vitest` (happy-dom + `@solidjs/testing-library`) |
| Input dispatch / gating order, view transitions, controller mapping | `src/lib/dispatchAction.test.ts` (matrix already covers INPUT-70..77, RT-*, IDLE-*; extend it) |
| A new component | Smoke render test minimum; add a real interaction test if the component owns nontrivial state (render via `@solidjs/testing-library`, wrap in `LauncherStoreProvider` if it reads the store) |
| MQTT contract (topic name, payload shape, action verb) | Unit test the helper (`extract_*`, `is_*_sentinel`, `Topics::new`); manual broker test for the full handler |
| The package format or the `side-launcher-cli` CLI | `cli/test/*.test.ts` (`bun:test`; `cli.test.ts` runs the commands as a subprocess) plus the Rust `games.rs` tests for the loader side |
| A controller button / axis mapping | `src-tauri/src/controller.rs::tests` (button table + axis matrix) and `src/lib/dispatchAction.test.ts` (downstream routing) |
| Anything user-visible going through the carousel, settings, in-game menu, or idle prompt | Component test (`@solidjs/testing-library`) plus `src/lib/dispatchAction.test.ts` for the input routing; full-session smoke is verified manually before a release |

Bug fixes should add the regression test before the fix. If a test catches the bug (like `markdown.test.ts` caught the `DocumentFragment.tagName` issue), prefer fixing the production code over deleting the test.

Case-ID comments in tests (`// UNIT-R-XX:`, `// INT-XX:`, etc.) map to an internally maintained test plan - keep existing IDs intact when refactoring so cases can be traced forward.

The debug-only hooks `_test_inspect_state` (Rust, behind `#[cfg(debug_assertions)]`) and `window.__APP_STATE__` / `window.__APP_ACTIONS__` (frontend, DEV only) remain available for manual inspection; `store.test.tsx` asserts the frontend hooks are exposed in DEV.

Before tagging a release, `bun run test:all` (Rust, Vitest and the side-launcher-cli suite) must be green; the rest of the gate is manual (full-session smoke, perf, soak, compositor matrix).

---

## Update checklist

When making any change, check whether the following also need updating:

- **`README.md`** - update if you add, remove, or significantly change a user-facing feature (controls, MQTT actions, system requirements, etc.)
- **`config.yaml.example`** - update if you add, rename, or remove any configuration field. Every option must be represented with a comment explaining it - except the SideQuest-only `remote:` section, which is documented in the web platform repo (`docs/launcher-setup.md`).
- **`docs/game-packages.md`** + **`cli/src/lib/package.ts`** - update both if you change the game package format (`games.rs`: manifest fields, image names, launcher types, controller layout keys).
- **`docs/`** - update the relevant doc file if you change architecture, backend behaviour, a launcher type, MQTT protocol, or the window management approach.
- **Tests** - every behaviour change needs a test in the layer that exercises it (see [Testing](#testing--what-to-add-when) above). Bug fixes get a regression test first; new commands/hooks/actions get at least one happy-path and one error-path test.
- **`package.json`, `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json`, `cli/package.json`** - the version number in all four must stay in sync. release-please bumps them together on every release PR; the `release` workflow verifies they match. See [docs/releasing.md](docs/releasing.md) for the full pipeline.
- **`src/types/index.ts`** - keep in sync with `src-tauri/src/types.rs` when changing shared types.

---

## Known quirks

- **GPU rendering** - the UI needs WebKitGTK's DMA-BUF renderer to stay at 60 fps. `WEBKIT_DISABLE_DMABUF_RENDERER=1` (CPU rendering, ~10 fps in the carousel) is only set when `ui.softwareRendering: true`, for a machine whose driver leaves the window blank. Never set it in scripts or by default.
- **Guide button (Xbox logo)** - only reported by the kernel if `xpadneo` is installed. `Button::Start` (≡ Menu) is the reliable fallback and is mapped to the same `"home"` action.
- **KDE Plasma FSP** - Focus Stealing Prevention must be set to None or Low for the in-game menu to work. See [docs/window-management.md](docs/window-management.md).
- **Bun, not npm** - running `npm install` in this repo will work (Bun is npm-compatible) but `bun install` is faster and produces a `bun.lock` file. Always commit `bun.lock`.
- **Dev config lookup** - in debug builds, the launcher checks for `config.yaml` in the working directory, and from `src-tauri/` (where `tauri dev` starts it) in the project root, before the standard `~/.local/share/bar.side-quest.launcher/config.yaml`. Keep a `config.yaml` in the repo root for local testing (it is gitignored); game packages are then read from `./games/` (also gitignored), and the Vite dev asset route serves them from there too.
