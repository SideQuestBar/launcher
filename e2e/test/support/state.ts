// SPDX-License-Identifier: GPL-3.0-or-later
//
// Helpers for reading SideLauncher's runtime state from a WebdriverIO spec.
//
// Two layers:
//   - getFrontendState() pulls the SolidJS store snapshot directly via
//     window.__APP_STATE__ (exposed by `src/store/index.tsx` when
//     import.meta.env.DEV is set, i.e. in any `tauri dev` build).
//   - getRustState() invokes the debug-only Tauri command
//     `_test_inspect_state` (registered behind #[cfg(debug_assertions)] in
//     `src-tauri/src/commands.rs`) which returns a coherent snapshot of
//     every cross-thread mutable field on the Rust side.

import type { LauncherState } from '../../../src/store';

export interface RustStateSnapshot {
  launcherStatus:
    | 'idle'
    | 'menu'
    | 'preLaunching'
    | 'launching'
    | 'playing'
    | 'overlay'
    | 'exiting';
  currentGameId: string | null;
  locked: boolean;
  onlyGameId: string | null;
  lockedCategoryId: string | null;
  slideshowActive: boolean;
  inGameIdlePromptActive: boolean;
  controllerCount: number;
  vibrationEnabled: boolean;
  vibrationSuppressed: boolean;
  gameRunning: boolean;
  gamePaused: boolean;
  currentRunningGameId: string | null;
  playtimeTotals: Record<string, number>;
}

export async function getFrontendState(): Promise<LauncherState> {
  return (await browser.execute(() => {
    const w = window as unknown as { __APP_STATE__?: LauncherState };
    if (!w.__APP_STATE__) {
      throw new Error('window.__APP_STATE__ missing - is this a release build?');
    }
    // Deep clone so the WebDriver serialisation doesn't choke on Solid proxies.
    return JSON.parse(JSON.stringify(w.__APP_STATE__));
  })) as LauncherState;
}

export async function getRustState(): Promise<RustStateSnapshot> {
  return (await browser.execute(async () => {
    type TauriGlobal = { core?: { invoke: (cmd: string) => Promise<unknown> } };
    const w = window as unknown as { __TAURI__?: TauriGlobal };
    if (!w.__TAURI__?.core) {
      throw new Error('window.__TAURI__.core missing - not running under tauri-driver?');
    }
    return await w.__TAURI__.core.invoke('_test_inspect_state');
  })) as RustStateSnapshot;
}

/**
 * Poll `getFrontendState()` until `predicate` returns true, up to
 * `timeoutMs`. Use sparingly - most input → state-change effects settle
 * within a single frame, so a single `pad.wait(120)` is usually enough.
 */
export async function waitForState(
  predicate: (s: LauncherState) => boolean,
  timeoutMs = 2000,
  intervalMs = 50,
): Promise<LauncherState> {
  const deadline = Date.now() + timeoutMs;
  let last: LauncherState | undefined;
  while (Date.now() < deadline) {
    last = await getFrontendState();
    if (predicate(last)) return last;
    await new Promise((r) => setTimeout(r, intervalMs));
  }
  throw new Error(
    `waitForState timed out after ${timeoutMs}ms; last state: ${JSON.stringify(last, null, 2)}`,
  );
}
