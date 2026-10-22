# Testing strategy

> **Status (June 2026):** the test suite is no longer aspirational. The repo
> ships ~240 Rust unit + integration tests and ~290 Vitest cases on the
> SolidJS side (pure-logic, store, dispatcher, and `@solidjs/testing-library`
> component tests). The former automated end-to-end suite (which drove the
> real binary through a browser-automation shim and a synthetic gamepad
> daemon) has been **retired**; the UI flows it used to drive (carousel, settings,
> in-game menu, idle prompt) are now covered by frontend component/unit tests
> plus `src/lib/dispatchAction.test.ts`, with a manual full-session smoke
> check at the release gate. The stable case IDs referenced in test comments
> (`UNIT-R-*`, `INT-*`, `LAUNCH-*`, …) map to an internally maintained test
> plan. The "what to add when" matrix lives in `CLAUDE.md`.
>
> This document is kept as a strategy overview - the reasoning behind the
> layered split, the coverage targets, and which surfaces are
> deliberately left to manual checks. Concrete test cases listed below
> have all landed; treat them as illustrations of the patterns, not as a
> to-do list. The **Historical** section near the end (the wave-based
> migration plan) is preserved for context.

## 1. Strategy overview

The launcher is a small but unusually-shaped application: a Rust backend with hard-to-mock dependencies (gilrs, X11/Wayland compositors, the kernel `/proc` filesystem, MQTT, real game subprocesses) glued to a SolidJS frontend that is mostly pure reactive state with a very thin DOM surface. The goal of this plan is to make the parts that *can* be tested cheaply actually be tested, and to be honest about the parts that cannot.

We test two automated layers, backed by a manual release-gate smoke check:

1. **Pure logic** in isolation - Rust functions with no I/O, SolidJS store actions, the i18n dictionary, country-code resolution. These are fast and have no environmental cost. They form the bulk of the suite.
2. **Behavioural integration** - the dispatcher (`src/lib/dispatchAction.ts`), the MQTT action handler, the `/proc` scanning logic with mocked filesystem, and `@solidjs/testing-library` component tests for the stateful UI surfaces (carousel, settings, in-game menu, idle prompt). These verify the wiring between modules without booting the whole app.

The most critical end-to-end user paths (boot → select → launch → in-game menu → close → quit) are no longer driven by an automated browser-automation suite; they are verified by a **manual full-session smoke check** before each release (see the manual checklist in §7).

We explicitly do **not** test:

- The gilrs event loop. We test our `map_button` table; we do not simulate USB HID events.
- Real compositor focus calls (`hyprctl`, `qdbus6`, `xdotool`). They are exercised manually on hardware.
- Real Steam, Proton, PCSX2, or DuckStation launches. The launchers are wired against a fake `executable` pointing at `/bin/sleep` in CI.
- WebKit rendering quirks. They show up immediately in manual smoke tests after a build.

CI runs Linux (Ubuntu, headless). All tests must pass on CI; tests that need a display, a controller, or an emulator are gated behind `#[ignore]` or test runner skip flags with explicit instructions on how to run them locally.

The Rust suite uses the standard `cargo test` runner with `#[cfg(test)]` modules co-located inside the file under test. The frontend suite uses **Vitest** (`bun run test:unit`) and runs `.test.ts(x)` files anywhere in `src/`. Component tests use `@solidjs/testing-library` on top of happy-dom. The full-session end-to-end path is verified manually (§7) rather than by an automated browser-automation suite. The MQTT payload contract is pinned by Rust unit tests on the payload builder (`build_state_payload`) and the action handlers; a full broker round-trip is part of the manual checklist.

Test naming follows existing language conventions: `snake_case_descriptions` for Rust (`fn expand_tilde_passes_through_when_no_tilde`), and `describe`/`it` strings for TypeScript (`it('wraps around at the end of the carousel')`).

## 2. Rust unit tests

All Rust unit tests live in inline `#[cfg(test)] mod tests { ... }` blocks at the bottom of the file under test. This keeps fixtures next to the code and avoids the visibility-juggling that comes with separate `tests/` files.

### `config::expand_tilde`

A trivial pure function but it sits on the path of every Proton, PCSX2, and DuckStation launch. The test cases are:

```rust
#[test]
fn expand_tilde_expands_leading_tilde_slash() {
    std::env::set_var("HOME", "/home/user");
    assert_eq!(expand_tilde("~/games/foo"), "/home/user/games/foo");
}

#[test]
fn expand_tilde_passes_through_absolute_paths() {
    assert_eq!(expand_tilde("/usr/bin/steam"), "/usr/bin/steam");
}

#[test]
fn expand_tilde_passes_through_when_no_leading_tilde() {
    assert_eq!(expand_tilde("./relative/path"), "./relative/path");
    assert_eq!(expand_tilde("relative/path"), "relative/path");
}

#[test]
fn expand_tilde_does_not_expand_tilde_user_form() {
    // We deliberately only handle "~/" - not "~user/" - so the input is returned verbatim.
    assert_eq!(expand_tilde("~root/x"), "~root/x");
}

#[test]
fn expand_tilde_returns_input_when_home_unset() {
    std::env::remove_var("HOME");
    assert_eq!(expand_tilde("~/foo"), "~/foo");
}
```

Tests that mutate `HOME` must run with `--test-threads=1` or use a serial-test guard. The simpler fix is to gate them behind a `#[serial]` attribute from the `serial_test` crate and add it to dev-dependencies.

### `config::load_config`

```rust
#[test]
fn load_config_minimal_succeeds() { /* categories as {label, games}; every optional section defaulted */ }

#[test]
fn load_config_rejects_legacy_inline_games() { /* a top-level `games:` list fails and names migrate:config */ }

#[test]
fn load_config_returns_err_on_missing_file() { /* assert "Failed to read" */ }

#[test]
fn load_config_ignores_removed_languages_list() { /* `ui.languages` warns, `ui.language` defaults to en */ }
```

Use the `tempfile` crate to create per-test config files. Keep the YAML inline as a raw string literal so the test is self-contained.

### `games` (package loader)

`src-tauri/src/games.rs` turns `games/<id>/` folders into `Game`s. Its inline tests build packages in a `TempDir`:

- minimal manifest loads; `players` / `releaseDate` numbers are coerced to strings; `country` accepts a string or a list;
- `description` as a block (split on blank lines, lines re-joined) or as a list;
- images discovered by convention (case-insensitive names, `screenshots/` sorted numerically, non-numeric files ignored, `launch/<n>` mapped onto the *n*-th option, stray launch images warned about);
- fatal errors: invalid folder name, missing required field, empty `launchers`, unknown launcher `type`; warnings: missing cover, unknown manifest / `controllerLayout` keys;
- `controllerLayout` aliases (`start` → `menu`, …) and relative launcher paths resolved into the package (`executable` default working dir);
- `load_library` skips broken packages, resolves category ids (slug fallback, duplicates dropped, unknown ids skipped, a game in several categories).

`src-tauri/tests/config_loading.rs` covers config + packages together (games dir next to the config file) and that the bundled default config loads.

The operator tooling in `scripts/` mirrors these rules in TypeScript (`scripts/lib/game-package.ts`); `scripts/game-package.test.ts` pins the validator, the YAML emitter and the `migrate:config` helpers so the two stay in step.

### `controller::map_button`

A table-driven test covers every variant we map plus a representative "unmapped" button:

```rust
#[test]
fn map_button_covers_every_documented_input() {
    use gilrs::Button::*;
    let cases: &[(gilrs::Button, Option<&str>)] = &[
        (South, Some("a")),
        (East, Some("b")),
        (West, Some("y")),
        (North, Some("x")),
        (LeftTrigger, Some("lb")),
        (RightTrigger, Some("rb")),
        (Mode, Some("home")),
        (Start, Some("home")),
        (DPadLeft, Some("nav_left")),
        (DPadRight, Some("nav_right")),
        (DPadUp, Some("nav_up")),
        (DPadDown, Some("nav_down")),
        (Select, None),
        (LeftThumb, None),
    ];
    for (btn, expected) in cases {
        assert_eq!(map_button(*btn), *expected, "button {:?}", btn);
    }
}
```

Because `map_button` is a private free function, this test sits inside `controller.rs`. There is also a small `is_repeatable` helper worth covering with one positive and two negative cases (`a`, `b`, `home` should not auto-repeat).

### `mqtt::build_state_payload`

The state payload is a public contract - it ships to MQTT subscribers including external automation. We pin its shape:

```rust
#[test]
fn build_state_payload_serializes_each_status() {
    for (variant, expected_str) in [
        (LauncherStatus::Idle, "idle"),
        (LauncherStatus::Menu, "menu"),
        (LauncherStatus::PreLaunching, "pre-launching"),
        (LauncherStatus::Launching, "launching"),
        (LauncherStatus::Playing, "playing"),
        (LauncherStatus::Overlay, "overlay"),
        (LauncherStatus::Exiting, "exiting"),
    ] {
        let shared = mock_shared(variant.clone(), Some("celeste".into()), false, None);
        let payload = build_state_payload(&shared);
        let json: serde_json::Value =
            serde_json::from_str(&serde_json::to_string(&payload).unwrap()).unwrap();
        assert_eq!(json["state"], expected_str);
        assert_eq!(json["game"], "celeste");
        assert_eq!(json["locked"], false);
        assert!(json["last_input"].is_string());
        assert!(json["only_game"].is_null());
    }
}

#[test]
fn build_state_payload_field_names_are_snake_case() {
    // Snapshot the exact key set so a serde rename regression is caught immediately.
    let shared = mock_shared(LauncherStatus::Menu, None, true, Some("celeste".into()));
    let json: serde_json::Value =
        serde_json::from_str(&serde_json::to_string(&build_state_payload(&shared)).unwrap()).unwrap();
    let keys: std::collections::BTreeSet<_> = json.as_object().unwrap().keys().cloned().collect();
    assert_eq!(
        keys,
        [
            "game",
            "in_game_idle_prompt_active",
            "last_input",
            "last_launch",
            "locked",
            "locked_category",
            "only_game",
            "slideshow",
            "state",
        ]
            .iter().map(|s| s.to_string()).collect()
    );
}
```

`mock_shared` is a tiny test helper that constructs a `SharedLauncherState` with a no-op `mpsc::channel()` for `publish_tx`. Add it once and reuse across the file.

### `mqtt::handle_action`

This function currently shells out to `systemctl` and `app_handle.restart()`, which we cannot run from a unit test. The pragmatic fix is to extract the side-effecting calls behind a small trait:

```rust
trait ActionEffects {
    fn restart(&self);
    fn reboot(&self);
    fn shutdown(&self);
}
```

Production code uses a struct that wraps `app_handle.restart()` and shells out for the system actions. Tests use a `RecordingEffects { calls: Mutex<Vec<&'static str>> }`. Tests then become:

```rust
#[test]
fn handle_action_lock_toggles_shared_state() { /* lock false -> true -> false */ }

#[test]
fn handle_action_only_game_sets_game_id() { /* publish "x" to cmd/only_game */ }

#[test]
fn handle_action_only_game_toggles_off_when_same_id_sent_twice() { /* asserts second call clears */ }

#[test]
fn handle_action_launch_game_with_unknown_id_is_a_noop() { /* status unchanged, no panic */ }

#[test]
fn handle_action_launch_game_without_gameId_field_is_a_noop() {}

#[test]
fn handle_action_restart_calls_effects() { /* RecordingEffects records "restart" exactly once */ }

#[test]
fn handle_action_reboot_calls_effects() {}

#[test]
fn handle_action_shutdown_calls_effects() {}

#[test]
fn handle_action_close_game_sets_status_to_exiting() {}

#[test]
fn handle_action_unknown_verb_is_a_noop() { /* publish to cmd/floob */ }

#[test]
fn handle_action_malformed_json_does_not_panic() { /* payload b"{not json" */ }
```

`launch_game` itself ends up invoking `GameProcessManager::launch`, which spawns processes. Either tag those tests `#[ignore]` and use `/bin/true` as the launcher, or refactor `launch_game` to take a closure for the spawn step. The closure approach is cleaner; do it as part of the same refactor that introduces `ActionEffects`.

### `game_process` /proc scanning

`find_children`, `find_process_by_cmdline`, `find_processes_by_cmdline`, and `all_descendants` (in `window_utils.rs`) all read `/proc` directly. To make them testable, extract a `ProcSource` trait:

```rust
pub trait ProcSource {
    fn read_dir(&self) -> Vec<u32>;                  // PIDs found under /proc
    fn read_status(&self, pid: u32) -> Option<String>;
    fn read_cmdline(&self, pid: u32) -> Option<Vec<u8>>;
}
```

Production has a `LinuxProcSource` that calls `std::fs`. Tests use a `MockProcSource { entries: Vec<MockProc> }` fixture. The functions become `find_children(src: &impl ProcSource, ppid: u32) -> Vec<u32>` and so on. Tests:

```rust
#[test]
fn find_children_returns_all_pids_with_matching_ppid() {
    let src = MockProcSource::new()
        .with(100, 1, "init")
        .with(200, 100, "steam")
        .with(201, 100, "reaper")
        .with(300, 200, "child-of-steam");
    assert_eq!(find_children(&src, 100), vec![200, 201]);
}

#[test]
fn find_children_returns_empty_for_unknown_ppid() {
    assert_eq!(find_children(&MockProcSource::new(), 999), Vec::<u32>::new());
}

#[test]
fn all_descendants_walks_full_tree_breadth_first() { /* asserts BFS order */ }

#[test]
fn all_descendants_returns_root_only_when_no_children() {}

#[test]
fn all_descendants_handles_orphaned_pid() { /* PID exists but has no parent in /proc */ }

#[test]
fn find_process_by_cmdline_matches_substring() {
    let src = MockProcSource::new()
        .with_cmdline(500, b"pcsx2-qt\0/games/thps4.iso\0");
    assert_eq!(find_process_by_cmdline(&src, "thps4.iso"), Some(500));
}

#[test]
fn find_process_by_cmdline_returns_none_when_no_match() {}

#[test]
fn find_processes_by_cmdline_returns_every_match() {
    let src = MockProcSource::new()
        .with_cmdline(700, b"reaper\0SteamLaunch\0AppId=504230\0--\0./game\0")
        .with_cmdline(701, b"pressure-vessel-wrap\0AppId=504230\0")
        .with_cmdline(702, b"steam\0AppId=999999\0"); // wrong app
    assert_eq!(
        find_processes_by_cmdline(&src, "AppId=504230\0"),
        vec![700, 701],
    );
}
```

### `game_process::kill_process_tree`

A real test would race the kernel; a useful smoke test is "does not panic on a non-existent root":

```rust
#[test]
fn kill_process_tree_is_a_noop_for_unknown_pid() {
    kill_process_tree(u32::MAX); // would panic if it tried to unwrap something
}
```

Anything more thorough requires spawning a real `/bin/sleep 60` child, calling `kill_process_tree(child.id())`, and asserting it died inside a deadline. Mark that as `#[ignore]` and document running it with `cargo test --ignored kill_process_tree_kills_real_child`.

### `mqtt_state::SharedLauncherState`

These helpers exist to insulate the rest of the code from poisoned mutexes. The unit tests verify the happy path and a basic concurrency sanity check:

```rust
#[test]
fn set_status_updates_field_and_triggers_publish() {
    let (tx, rx) = std::sync::mpsc::channel();
    let s = SharedLauncherState::new(tx);
    s.set_status(LauncherStatus::Playing);
    assert_eq!(*s.launcher_status.lock().unwrap(), LauncherStatus::Playing);
    assert!(rx.try_recv().is_ok());
}

#[test]
fn set_status_and_game_updates_both_atomically() {}

#[test]
fn concurrent_set_status_does_not_deadlock() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let s = SharedLauncherState::new(tx);
    let handles: Vec<_> = (0..16).map(|i| {
        let s = Arc::clone(&s);
        std::thread::spawn(move || {
            for _ in 0..1000 {
                s.set_status(if i % 2 == 0 { LauncherStatus::Menu } else { LauncherStatus::Playing });
            }
        })
    }).collect();
    for h in handles { h.join().unwrap(); }
    // We don't assert a specific final value; success = no deadlock and no poisoned lock.
    assert!(s.launcher_status.lock().is_ok());
}
```

Loom would be more rigorous but is overkill for a kiosk launcher; the std::thread test catches the regressions we actually care about.

## 3. Frontend unit tests

Frontend unit tests run with Vitest (`bun run test:unit`) and live next to the file they test (`store/index.tsx` -> `store/index.test.tsx`). Pure-logic tests need no DOM. Tests that touch reactive primitives wrap their assertions in `createRoot(dispose => { ... dispose(); })` so SolidJS's reactivity graph cleans up between cases.

### `store/index.tsx`

Every action needs at least one test, with extra coverage for the modular-arithmetic carousel paths:

```ts
describe('navigateCarousel', () => {
  it('moves selectedGameIndex forward on right', () => {/* 0 -> 1 with three games */});
  it('moves selectedGameIndex backward on left', () => {});
  it('wraps from last to first on right', () => {/* idx 2 with 3 games -> 0 */});
  it('wraps from first to last on left', () => {/* idx 0 with 3 games -> 2 */});
  it('is a no-op when filtered list is empty', () => {});
  it('is a no-op when only one game in category', () => {/* idx stays at 0 */});
  it('does nothing when onlyGameId is set', () => {});
  it('resets selectedScreenshotIndex to 0', () => {});
});

describe('navigateCategory', () => {
  it('moves to next category', () => {});
  it('wraps from last to first', () => {});
  it('resets selectedGameIndex and selectedScreenshotIndex', () => {});
  it('is a no-op when no categories', () => {});
  it('does nothing when onlyGameId is set', () => {});
});

describe('navigateScreenshot', () => {
  it('cycles through screenshotUrls', () => {});
  it('wraps in both directions', () => {});
  it('uses the only-game when onlyGameId is set', () => {});
});

describe('setSelectedCategory', () => {
  it('resets indices to 0', () => {});
});

describe('setData', () => {
  it('keeps categories in config order', () => {});
  it('selects the first category', () => {});
  it('synthesises an "All games" category when none are configured', () => {});
  it('handles empty categories list without throwing', () => {});
});

describe('adjustControllerCount', () => {
  it('clamps at 0', () => {/* count=0, delta=-1 -> 0 */});
  it('adds positive deltas', () => {});
});

describe('setGameRunning', () => {
  it('clears runningGameId when running=false', () => {});
});
```

A small helper builds a populated store with N categories and games; this avoids 200 lines of fixture boilerplate spread across cases.

### `App.tsx` dispatcher

`App.tsx` currently inlines a large switch over `ControllerAction` inside its `controller_input` event handler. The first refactor before adding tests is to extract that into a free function:

```ts
export function dispatchAction(
  action: ControllerAction,
  state: LauncherState,
  actions: LauncherActions,
  context: { closeIngameMenu: () => void; openSettings: () => void; ... },
): void
```

With that signature, tests become a flat input/expected-state matrix:

```ts
describe('dispatchAction', () => {
  it('nav_right advances the carousel when view=carousel', () => {});
  it('nav_right does nothing when view=settings', () => {/* settings has its own dispatcher */});
  it('a launches the selected game when view=carousel and not locked', () => {});
  it('a does nothing when locked', () => {});
  it('y opens the menu directly into the Help subview from the carousel', () => {
    // Asserts setSettingsInitialSubView('help') was called and view became 'settings'.
  });
  it('y closes settings back to the carousel when view=settings', () => {});
  it('b closes settings when view=settings', () => {});
  it('home opens ingame menu when gameRunning is true', () => {});
  it('home opens the settings menu (main list) when no game is running', () => {});
  it('lb cycles to previous category', () => {});
  it('rb cycles to next category', () => {});
  // ...one case per (action, view) pair we actually handle
});
```

Use `vi.fn()`/`bun:test`'s `mock()` for the context callbacks and assert call counts.

### `components/CenterPanel.tsx` country resolution

The country code -> flag emoji + display name logic (`resolveCountry`, `SUBDIVISION_FLAGS`) is pure and forms a quiet third of the metadata panel. Tests:

```ts
describe('resolveCountry', () => {
  it('returns flag and name for ISO-3166 alpha-2 codes', () => {/* JP -> 🇯🇵 / Japan */});
  it('lowercases the input before lookup', () => {/* "jp" -> 🇯🇵 */});
  it('uses SUBDIVISION_FLAGS for GB-ENG, GB-SCT, etc.', () => {});
  it('returns null/undefined for unknown codes', () => {/* "ZZ" */});
  it('returns null for empty string', () => {});
});
```

### i18n parity

A structural test that walks the translation trees and asserts every leaf key in `en.ts` exists in `de.ts` and `fr.ts`:

```ts
import en from '../i18n/en';
import de from '../i18n/de';
import fr from '../i18n/fr';

function leafKeys(obj: unknown, prefix = ''): string[] { /* recurse, ignore arrays */ }

describe('i18n parity', () => {
  const enKeys = leafKeys(en).sort();
  it('de has every key en has', () => {
    expect(leafKeys(de).sort()).toEqual(enKeys);
  });
  it('fr has every key en has', () => {
    expect(leafKeys(fr).sort()).toEqual(enKeys);
  });
  it('country dictionary covers ISO-3166 alpha-2 codes used by example games', () => {
    // Walk config.yaml.example, collect country fields, assert each has a translation.
  });
});
```

This is a single afternoon's work and prevents the drip of missing translations that the codebase would otherwise accumulate.

## 4. Component / integration tests

`@solidjs/testing-library` is the right tool for a small set of higher-value flows. The goal is not to render every component - most are trivial display layers - but to verify the handful of stateful UI paths that would be tedious to debug from logs.

### `SettingsMenu`

```ts
it('opens to the main panel by default', () => {});
it('navigates main -> preferences -> back to main', () => {/* press a on Settings item, press b */});
it('opens directly into the Help subview when the initial-subview hint is set', () => {
  // setSettingsInitialSubView('help'); render <SettingsMenu />; assert subView === 'help'.
});
it('back from Help in shortcut mode closes the menu (does not return to the main list)', () => {});
it('back from Help when entered via the menu item returns to the main list', () => {});
it('confirm dialog focuses Cancel by default', () => {/* danger-by-default policy */});
it('confirm dialog Close Game button calls the close handler', () => {});
```

Drive input via `fireEvent.keyDown` rather than synthesising controller events; the dispatcher used by the settings menu reads from the same `dispatchSettingsInput` channel.

### `GameCarousel`

```ts
it('renders one slot per game in the active category', () => {});
it('highlights the slot matching selectedGameIndex', () => {});
it('shows nothing when filteredGames is empty', () => {});
```

Use a six-game fixture with two categories and assert via `screen.getAllByRole('option')` (or whatever role the carousel slots end up exposing).

### `LaunchCountdown`

```ts
it('counts down from launchDelaySecs to 0', () => {
  vi.useFakeTimers();
  // render with launchDelaySecs=3, advance 3000ms in 1000ms steps, assert text per step.
});

it('calls onComplete when the countdown reaches 0', () => {});
it('cancels the countdown when unmounted', () => {/* no setState-after-unmount */});
```

### `LockOverlay`

```ts
it('renders when state.locked is true', () => {});
it('does not render when state.locked is false', () => {});
it('blocks pointer events on whatever sits beneath it', () => {/* pointer-events: all */});
```

## 5. Full-session smoke (manual)

There used to be an automated end-to-end layer here (a browser-automation shim
driving the real binary, fed by a synthetic gamepad daemon). **It has been
retired.** The UI
behaviour it asserted was slow to run, fragile against compositor/WebKit timing,
and duplicated logic that is cheaper to test directly. Each flow it covered now
lives in a faster, more reliable layer:

| Former E2E scenario | Now covered by |
|---|---|
| Boot → carousel renders, first category selected | `store/index.test.tsx` (`setData` selects first category) + manual smoke |
| Carousel right/left wrap, category cycle | `store/index.test.tsx` (`navigateCarousel` / `navigateCategory`) + `GameCarousel` component test |
| Open menu, `b` back to carousel, `y` Help shortcut | `src/lib/dispatchAction.test.ts` + `SettingsMenu` component test |
| Help menu item renders bundled `help.md` | `SettingsMenu` component test |
| UI language follows `ui.language` | i18n runtime tests + store tests (`setUiConfig`) |
| `lock` via MQTT shows `LockOverlay`; input ignored while locked | `handle_action` Rust test (lock toggles shared state) + `LockOverlay` component test + `dispatchAction.test.ts` (input gating while locked) |
| Launch a real `/bin/sleep` process, in-game menu, close, quit | **manual full-session smoke** (§7) |

The one thing the component/unit layers cannot reproduce is a real launcher boot
that spawns a child process, focuses the game window through the compositor, and
pauses/resumes/closes it. That round-trip is the **manual full-session smoke
check** at the release gate: boot → select a game → launch → open the in-game
menu → close the game → quit the launcher. It is listed in the manual checklist
(§7) and is a required release-gate item.

## 6. MQTT contract

The MQTT payload format is an external contract: home automations and the bar's monitoring dashboard read it. Drift here is silent and damaging, so the payload shape and the action-verb set are pinned by Rust unit tests rather than left to a live broker round-trip.

The drift guard is two-layered:

1. **Payload shape** - `build_state_payload` has snapshot-style unit tests (section 2) that pin the exact snake_case key set and the string value of every `LauncherStatus` variant. A serde rename or a new/removed field fails the test immediately.
2. **Action-verb coverage** - the `handle_action` test matrix (section 2) asserts that **every documented action verb is recognised** and produces the expected state change or recorded side effect, with no silent regression to an "unknown action" warning:

   ```rust
   // one handle_action test per verb:
   // lock, launch_game, close_game, only_game, restart, reboot, shutdown
   ```

   For `restart`, `reboot`, and `shutdown` we don't actually want the test box to reboot. The `ActionEffects` trait introduced in section 2 lets the tests inject a `RecordingEffects` fake that records the call instead of performing it.

These unit tests run on every PR via `cargo test`. A full broker round-trip (boot the launcher against a `mqtt.host: localhost` block, publish each `cmd/<verb>`, and confirm the published `state` JSON over the wire) is part of the **manual checklist** (§7) - it is the one place a real Mosquitto is needed, and it doubles as the release-time verification that the wire format still matches `docs/mqtt.md`.

## 7. Manual test checklist

Some things genuinely cannot be automated for a launcher running on real arcade hardware. This checklist is the release gate. Walk through it on the kiosk before deploying a new build.

**Controllers**

- Plug in an Xbox One controller via USB. Carousel responds to D-pad and thumbstick within 200 ms.
- Same with an Xbox One controller via Bluetooth (xpadneo).
- Same with a PS4 DualShock via USB.
- Same with an 8BitDo Pro 2 via USB.
- Disconnect the active controller mid-session. The footer count drops; no crash.
- Reconnect the same controller. Count returns to its previous value (no double-count).
- Launch a game, then disconnect the controller, then press the Guide button: launcher should ignore (it's gone).

**Steam launch + Guide pause/resume**

For each of Hyprland, KDE Plasma (Wayland), and X11 (XFCE or i3):
- Launch a Steam game from the carousel. Game window appears within 30 s.
- Press the Guide button. Game pauses (frame-frozen), launcher window is on top.
- Select Resume in the in-game menu. Game window returns to focus and unfreezes within 1 s.
- Press Guide again, select Quit. Game closes; launcher returns to carousel.

**Emulators**

- PCSX2 launch + close on a real ISO. Confirm `runners.pcsx2.defaultArgs` is honoured (game launches in fullscreen).
- DuckStation launch + close on a real .bin/.cue. Same fullscreen check.
- Per-game `extraArgs` overrides the global default (test by adding `extraArgs: []` to one game and confirming it does NOT inherit `-fullscreen`).

**Proton**

- A real Windows game (e.g. a small free .exe) launches via Proton.
- The per-game prefix directory is created under `~/.proton/<exe-name>` if no `prefix:` is set.
- A custom `prefix:` value is honoured.
- `extraEnv` (e.g. `DXVK_HUD: "1"`) takes effect.

**Game packages and launch options**

- `bun run games:import` a zipped package; it appears in its category after a restart, with cover, background, logo and screenshots.
- A game with one launch option starts directly on **A**.
- A game with several launch options: **A** and **down** open the picker; left/right move, the focused option's picture/label/description show; **A** launches that option; **B** and **up** close it. A long description scrolls first, then **down** opens the picker.
- A packaged executable with a relative `path` starts with its own folder as working directory.
- In-game menu → Help shows the controller layout and `help.md`; a game without either shows the general help.
- A broken package (e.g. delete its `title`) is skipped with an error in the log; the other games still load.
- The UI language matches `ui.language` and Settings → Preferences has no language row.

**Audio**

- Volume slider in Settings actually changes system volume on PulseAudio.
- Same on PipeWire (with pipewire-pulse).
- Mute / unmute survives a relaunch.

**System controls**

- Restart action in the menu actually restarts the launcher binary.
- Shutdown action calls `systemctl poweroff` (test on a VM the first time).
- Reboot via MQTT calls `systemctl reboot` (same).
- `ui.allowRestart: false` removes the Restart entry from the menu.

**MQTT broker round-trip**

- Point the launcher at a `mqtt.host: localhost` block and run a local Mosquitto. Subscribe to `gamestation/<machine-id>/state`.
- Publish each documented `cmd/<verb>` (`lock`, `launch_game`, `close_game`, `only_game`, `restart`, `reboot`, `shutdown`) and confirm the next published `state` JSON matches `docs/mqtt.md` (correct field names + semantic values, e.g. `locked: true` after `lock`).
- This is the release-time confirmation that the on-the-wire payload still matches the documented contract that the Rust unit tests pin in shape.

**Full-session smoke**

- Boot the release build → carousel renders, first category selected.
- Select a game → launch → the in-game menu opens on the Home/Guide button → close the game → the launcher returns to the carousel → quit the launcher.
- This is the path the retired automated E2E suite used to drive; it is now verified here by hand.

**Window management edge cases**

- KDE: Focus Stealing Prevention set to "Extreme" - confirm the in-game menu fails to focus the launcher (documented limitation, not a regression).
- Hyprland with launcher started under systemd (no `HYPRLAND_INSTANCE_SIGNATURE` in env): confirm the instance-directory fallback (`$XDG_RUNTIME_DIR/hypr`, or `/tmp/hypr` before Hyprland 0.40) works.

## 8. Coverage goals and non-goals

> **Historical:** sections 8-10 below capture the original planning document
> and predate some refactors (file locations, runner choices). For the
> current state of the suite see §1-§7; for the actual tooling see
> `package.json` (Vitest, not `bun test`).

Targets are deliberately modest. They exist so PRs notice when they regress an area; they are not the goal in themselves.

- **Rust**: ≥70% line coverage measured by `cargo-tarpaulin --skip-clean`, excluding `window_utils.rs` (compositor shells) and the process-spawning paths in `game_process.rs` (the `launch_steam`, `launch_with_iso_scan`, `launch_proton`, `spawn_and_monitor` functions). Covered modules should reach ≥85%.
- **TypeScript**: ≥80% line coverage on `src/store/` and on the `dispatchAction` function in `src/App.tsx`. ≥60% overall - the rest is mostly thin display components.
- **MQTT contract**: 100% of documented action verbs and 100% of `LauncherStatus` variants must appear in at least one assertion.

We deliberately do **not** target coverage on:

- `src-tauri/src/window_utils.rs` - every line is `Command::new().output()` against a binary we can't mock cheaply. Manual testing covers these.
- `src-tauri/src/controller.rs` event loop - gilrs is event-driven and headless-tests of it are a bigger investment than the launcher needs.
- React-equivalent display components (`Background`, `BottomBar`, `EasterEggOverlay`) - visual regressions surface in dev.

## 9. Tooling and CI integration

Add a `test` and `test:coverage` script to `package.json`:

```json
{
  "scripts": {
    "test": "bun test",
    "test:coverage": "bun test --coverage"
  }
}
```

CI runs three jobs in parallel on every PR:

1. `bun run lint && bun test` - fast, gates merges.
2. `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test` - also fast.
3. `cargo test --ignored kill_process_tree_kills_real_child` and any other `#[ignore]`-tagged tests we want CI to run nightly (use a `nightly` workflow rather than per-PR).

The full-session smoke and the MQTT broker round-trip are manual release-gate checks (§7), not CI jobs.

Tests that need a real display, real hardware, or that mutate `HOME`/`XDG_RUNTIME_DIR` must be marked `#[ignore]` (Rust) or `it.skip` with a comment (TypeScript). The comment must say *why* it is skipped and *how* to run it locally - future-you will not remember.

Coverage is collected with `cargo-tarpaulin` (Rust) and `bun test --coverage` (TypeScript). Both produce LCOV output; both feed into Codecov on PRs. Set the Codecov target to "informational" rather than blocking - the goal is a visible signal, not a merge gate.

## 10. Suggested test directory layout

```
src-tauri/src/
  config.rs                    ← #[cfg(test)] mod tests at bottom
  controller.rs                ← #[cfg(test)] mod tests at bottom
  game_process.rs              ← #[cfg(test)] mod tests at bottom
  mqtt.rs                      ← #[cfg(test)] mod tests at bottom
  mqtt_state.rs                ← #[cfg(test)] mod tests at bottom
  window_utils.rs              ← #[cfg(test)] mod tests for all_descendants only
  proc_source.rs               ← new: ProcSource trait + LinuxProcSource + MockProcSource

src/
  App.tsx
  App.test.tsx                 ← dispatchAction matrix
  store/
    index.tsx
    index.test.tsx             ← carousel/category math, every action method
  components/
    CenterPanel.tsx
    CenterPanel.test.tsx       ← resolveCountry only
    SettingsMenu.tsx
    SettingsMenu.test.tsx
    GameCarousel.tsx
    GameCarousel.test.tsx
    LaunchCountdown.tsx
    LaunchCountdown.test.tsx
    LockOverlay.tsx
    LockOverlay.test.tsx
  i18n/
    parity.test.ts             ← walks en/de/fr trees

scripts/
  game-package.test.ts         ← package validator, YAML emitter, migrate:config helpers
  vite-dev-assets.test.ts      ← dev asset route (traversal, games-dir routing)

src-tauri/tests/                ← integration tests (Tauri commands, /proc, disk I/O)
```

The `proc_source.rs` module is the only new production file the test plan requires. It exists to make `find_children` etc. testable without `/proc`.

## 11. Migration plan

**Historical:** this section describes the original wave-based test rollout
written when the codebase had no tests. All four waves have landed. The
content below is kept for context on how the suite was bootstrapped.

This codebase has zero tests today. Adding the full plan in one go is unrealistic; the four-wave plan below is what we'll actually do.

**Wave 1 - pure-function unit tests (one afternoon).** The lowest-friction wins. Add `expand_tilde` tests (5 cases, no mocks). Add `map_button` table-driven test. Add the entire `store/index.tsx` test file - every action method, every wrap-around case. Add the i18n parity test. Wire up `bun test` and `cargo test` in CI. After this wave the repo has ~50 tests and a green CI job that catches the most likely future regressions (carousel wrap-around math and missing translations).

**Wave 2 - testable abstractions (one day).** Introduce `ProcSource` and refactor the `/proc`-scanning functions to take it. Introduce `ActionEffects` and refactor `handle_action`. Add the `mqtt::handle_action` test matrix and the `find_*` /proc tests. Add `build_state_payload` snapshot tests. Add `config::load_config` round-trip tests.

**Wave 3 - component tests (one day).** Set up `@solidjs/testing-library` + jsdom in the Bun test config. Add `SettingsMenu`, `GameCarousel`, `LaunchCountdown`, `LockOverlay` tests. Refactor `App.tsx` to extract `dispatchAction` and add the action matrix.

**Wave 4 - contract + full-session smoke (one to two days).** Pin the MQTT payload shape and action-verb set in `build_state_payload` / `handle_action` unit tests (section 2), backed by the `ActionEffects` fake. Document the manual MQTT broker round-trip and the manual full-session smoke (§7). (An automated browser-automation E2E layer was bootstrapped during this wave but has since been **retired** - see §5 for why and for the component/unit tests that replaced it.)

After Wave 4 the testing story is complete. Future work is **maintenance**: every new feature comes with a unit test for its store action, every new MQTT verb comes with a contract test, every new launcher type comes with a `load_config` round-trip case. The structure is in place; the cost of adding a test is small.

The single thing that most justifies starting Wave 1 today is the carousel math: it has the wrap-around `(((x % n) + n) % n)` idiom in three places, each with a slightly different "is the only-game mode active?" guard, and every regression there breaks the launcher's most-used interaction. Tests for that alone repay the setup cost of the suite.
