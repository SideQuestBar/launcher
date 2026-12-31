// SPDX-License-Identifier: GPL-3.0-or-later
/**
 * One page of a SideQuest platform leaderboard, fetched as its id, its period
 * or the signed-in player change. Shared by the main screen's panel and the
 * in-game menu.
 */
import { invoke } from '@tauri-apps/api/core';
import { createEffect, createSignal, on, onCleanup } from 'solid-js';
import type { LeaderboardAction } from '../lib/eventBus';
import { cyclePeriod, type LeaderboardPage, type LeaderboardPeriod } from '../lib/leaderboard';
import { log } from '../lib/log';
import { countUsage } from '../lib/usage';

/** Wait this long after the focus settles before asking the platform. */
export const FETCH_DEBOUNCE_MS = 250;
/** A page fetched this recently is shown again without asking. */
export const CACHE_MS = 30_000;
/** The platform couldn't be reached: ask again after this long. */
export const RETRY_MS = 30_000;

const cache = new Map<string, { at: number; page: LeaderboardPage }>();
/** By player, too: a page shows where they stand, and may arrive after they left. */
const cacheKey = (player: string | undefined, id: string, period: LeaderboardPeriod | null) =>
  `${player ?? ''}|${id}|${period ?? ''}`;

/** Forget every fetched page (scores may have changed). */
export function clearLeaderboardCache(): void {
  cache.clear();
}

export interface LeaderboardPageState {
  /** Null until it is there, and while the platform can't be reached. */
  page: () => LeaderboardPage | null;
  /** The last request failed; the next one follows by itself. */
  failed: () => boolean;
  /** A page is on its way. */
  fetching: () => boolean;
  switchPeriod: (dir: LeaderboardAction) => void;
}

export function useLeaderboardPage(
  id: () => string | null,
  playerId: () => string | undefined,
): LeaderboardPageState {
  // null: the leaderboard's first enabled period, as the platform picks it.
  const [period, setPeriod] = createSignal<LeaderboardPeriod | null>(null);
  const [page, setPage] = createSignal<LeaderboardPage | null>(null);
  const [failed, setFailed] = createSignal(false);
  const [reload, setReload] = createSignal(0);

  createEffect(on(id, () => setPeriod(null), { defer: true }));

  let timer: ReturnType<typeof setTimeout> | undefined;
  let seq = 0;
  let fetching = false;
  createEffect(() => {
    const board = id();
    const wanted = period();
    const player = playerId();
    reload();
    clearTimeout(timer);
    const request = ++seq;
    fetching = false;
    if (!board) {
      setPage(null);
      return;
    }
    const hit = cache.get(cacheKey(player, board, wanted));
    if (hit && Date.now() - hit.at < CACHE_MS) {
      setFailed(false);
      setPage(hit.page);
      return;
    }
    // Keep the rows of the same leaderboard while switching its period.
    setPage((current) => (current?.leaderboard.id === board ? current : null));
    fetching = true;
    timer = setTimeout(async () => {
      try {
        const fetched = await invoke<LeaderboardPage>('get_leaderboard', {
          id: board,
          period: wanted,
        });
        const at = Date.now();
        cache.set(cacheKey(player, board, wanted), { at, page: fetched });
        cache.set(cacheKey(player, board, fetched.period), { at, page: fetched });
        if (request !== seq) return;
        fetching = false;
        setFailed(false);
        setPage(fetched);
      } catch (err) {
        log.debug(`leaderboard ${board} unavailable: ${JSON.stringify(err)}`);
        if (request !== seq) return;
        fetching = false;
        setFailed(true);
        setPage(null);
        // The periods switch by themselves: without a retry, one failed
        // request would hide the panel until the focus moves.
        timer = setTimeout(() => setReload((n) => n + 1), RETRY_MS);
      }
    }, FETCH_DEBOUNCE_MS);
  });
  onCleanup(() => {
    clearTimeout(timer);
    seq++;
  });

  const switchPeriod = (dir: LeaderboardAction) => {
    const current = page();
    if (!current) return;
    // From the period asked for, not the one on screen: quick presses add up
    // while a page is still loading.
    const next = cyclePeriod(current.leaderboard.periods, period() ?? current.period, dir);
    if (next !== (period() ?? current.period)) countUsage('leaderboard_period');
    setPeriod(next);
  };

  return { page, failed, fetching: () => fetching, switchPeriod };
}
