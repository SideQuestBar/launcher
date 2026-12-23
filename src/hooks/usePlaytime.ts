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
 * All timestamps are monotonic (`performance.now()`), matching the
 * `gameStartedAt` instant recorded by `useGameLifecycle`.
 *
 * The hook also tracks lock state so that time spent locked (game paused
 * via `apply_lock` / SIGSTOP) is subtracted from the displayed total - a
 * locked game is genuinely not being played, and the user-visible "Played:
 * 32m" should reflect that. The ticker is gated off while locked so the
 * displayed string also doesn't drift up while the screen is black.
 *
 * The hook is owned at LauncherApp scope so the memos remain valid for the
 * whole app lifetime; the ticker effect handles its own enable/disable on
 * `state.gameRunning` and `state.locked`.
 */
import { createEffect, createMemo, createSignal, onCleanup } from 'solid-js';
import type { LauncherState } from '../store';
import type { Game } from '../types';

export interface UsePlaytimeArgs {
  /** Reactive launcher state - read for `gameRunning`, `locked`, `playtimes`, `launchingGame`. */
  state: LauncherState;
  /**
   * Monotonic instant (`performance.now()`) the current `game_started`
   * event fired; `0` when no session is active. Every clock read in this
   * hook uses the same monotonic base so an NTP step mid-session can't
   * make the displayed playtime jump or go backwards.
   */
  gameStartedAt: () => number;
  /** Currently-running game, or `null` if no game is running. */
  runningGame: () => Game | null;
}

export interface UsePlaytimeResult {
  /**
   * Seconds elapsed in the current session, earlier tries of a restarted game
   * included - zero when no game is running.
   */
  sessionPlaytimeSecs: () => number;
  /** Persisted lifetime total + live session, in seconds. */
  totalPlaytimeSecs: () => number;
  /**
   * The game stopped. `restarting`: the session goes on once it is back. Call
   * while `gameRunning` and `gameStartedAt` still say how long it ran.
   */
  endPlaytime: (restarting: boolean) => void;
}

export function usePlaytime(args: UsePlaytimeArgs): UsePlaytimeResult {
  const { state, gameStartedAt, runningGame } = args;

  const [nowMs, setNowMs] = createSignal(performance.now());
  /**
   * Total milliseconds spent locked since the game started, EXCLUDING the
   * current locked window if one is open. The current window contributes
   * via `lockedSinceMs` until the lock is released, at which point the
   * window's duration is added here and `lockedSinceMs` is cleared.
   */
  const [lockedDurationMs, setLockedDurationMs] = createSignal(0);
  /**
   * Monotonic timestamp at which the current lock began, or `null` when
   * not locked. Driving the displayed time off `gameStartedAt` plus a
   * subtracted lockedDuration keeps the math simple and resilient to
   * back-to-back lock toggles.
   */
  const [lockedSinceMs, setLockedSinceMs] = createSignal<number | null>(null);

  /** Seconds of this session played before the game was last restarted. */
  const [carriedSecs, setCarriedSecs] = createSignal(0);

  // Tick only while a game is running AND the launcher isn't locked. The
  // displayed time freezes at the last tick when lock fires; the ticker
  // re-arms when lock releases.
  createEffect(() => {
    if (!state.gameRunning) return;
    if (state.locked) return;
    const id = window.setInterval(() => setNowMs(performance.now()), 1000);
    onCleanup(() => window.clearInterval(id));
  });

  // Lock-state edge tracker. Captures the lock-start timestamp on rising
  // edge; rolls the elapsed duration into `lockedDurationMs` on falling
  // edge. Reset on game stop is handled by the game-stopped path bumping
  // `gameStartedAt(0)`, plus the explicit reset below when a fresh
  // `game_started` arrives.
  createEffect(() => {
    if (!state.gameRunning) return;
    if (state.locked && lockedSinceMs() === null) {
      setLockedSinceMs(performance.now());
    } else if (!state.locked && lockedSinceMs() !== null) {
      const start = lockedSinceMs() ?? performance.now();
      setLockedDurationMs((prev) => prev + (performance.now() - start));
      setLockedSinceMs(null);
    }
  });

  // New session → reset accumulated locked time.
  createEffect(() => {
    const startedAt = gameStartedAt();
    if (startedAt > 0) {
      setLockedDurationMs(0);
      setLockedSinceMs(null);
    }
  });

  /** Seconds since the game was last started. */
  const runPlaytimeSecs = createMemo(() => {
    if (!state.gameRunning || gameStartedAt() === 0) return 0;
    const since = lockedSinceMs();
    const liveLocked = since !== null ? performance.now() - since : 0;
    const sessionMs = Math.max(0, nowMs() - gameStartedAt() - lockedDurationMs() - liveLocked);
    return Math.floor(sessionMs / 1000);
  });

  const sessionPlaytimeSecs = createMemo(() =>
    state.gameRunning ? carriedSecs() + runPlaytimeSecs() : 0,
  );

  const totalPlaytimeSecs = createMemo(() => {
    const target = runningGame() ?? state.launchingGame;
    if (!target) return 0;
    const persisted = state.playtimes[target.id] ?? 0;
    // The backend has already added the earlier tries to the persisted total.
    return persisted + runPlaytimeSecs();
  });

  const endPlaytime = (restarting: boolean) => {
    const run = runPlaytimeSecs();
    setCarriedSecs((earlier) => (restarting ? earlier + run : 0));
  };

  return { sessionPlaytimeSecs, totalPlaytimeSecs, endPlaytime };
}
