// SPDX-License-Identifier: GPL-3.0-or-later
/**
 * Live playtime memos for the consolidated PlayingView.
 *
 * Backend persistence (`playtime.rs` + `commands::get_playtimes`) only
 * updates the lifetime total when a game stops; without a frontend ticker
 * the menu's "Playing for…" line would freeze at the pre-session value for
 * the entire session. This hook drives a 1 Hz `nowMs` clock that ticks only
 * while a game is running and exposes two memos derived from it.
 *
 * The hook is owned at LauncherApp scope so the memos remain valid for the
 * whole app lifetime; the ticker effect handles its own enable/disable on
 * `state.gameRunning`.
 */
import { createEffect, createMemo, createSignal, onCleanup } from 'solid-js';
import type { LauncherState } from '../store';
import type { Game } from '../types';

export interface UsePlaytimeArgs {
  /** Reactive launcher state — read for `gameRunning`, `playtimes`, `launchingGame`. */
  state: LauncherState;
  /** Wall-clock instant the current `game_started` event fired (ms since epoch). */
  gameStartedAt: () => number;
  /** Currently-running game, or `null` if no game is running. */
  runningGame: () => Game | null;
}

export interface UsePlaytimeResult {
  /** Seconds elapsed in the current session — zero when no game is running. */
  sessionPlaytimeSecs: () => number;
  /** Persisted lifetime total + live session, in seconds. */
  totalPlaytimeSecs: () => number;
}

export function usePlaytime(args: UsePlaytimeArgs): UsePlaytimeResult {
  const { state, gameStartedAt, runningGame } = args;

  const [nowMs, setNowMs] = createSignal(Date.now());
  createEffect(() => {
    if (!state.gameRunning) return;
    const id = window.setInterval(() => setNowMs(Date.now()), 1000);
    onCleanup(() => window.clearInterval(id));
  });

  const sessionPlaytimeSecs = createMemo(() => {
    if (!state.gameRunning || gameStartedAt() === 0) return 0;
    const sessionMs = Math.max(0, nowMs() - gameStartedAt());
    return Math.floor(sessionMs / 1000);
  });

  const totalPlaytimeSecs = createMemo(() => {
    const target = runningGame() ?? state.launchingGame;
    if (!target) return 0;
    const persisted = state.playtimes[target.id] ?? 0;
    return persisted + sessionPlaytimeSecs();
  });

  return { sessionPlaytimeSecs, totalPlaytimeSecs };
}
