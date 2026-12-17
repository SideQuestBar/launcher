// SPDX-License-Identifier: GPL-3.0-or-later
import { invoke } from '@tauri-apps/api/core';
import { Trophy } from 'lucide-solid';
import {
  createEffect,
  createMemo,
  createSignal,
  For,
  on,
  onCleanup,
  onMount,
  Show,
} from 'solid-js';
import { locale, t } from '../i18n';
import { subscribe } from '../lib/eventBus';
import {
  cyclePeriod,
  formatScore,
  type LeaderboardPage,
  type LeaderboardPeriod,
  leaderboardToShow,
} from '../lib/leaderboard';
import { log } from '../lib/log';
import { useLauncherStore } from '../store';
import s from './LeaderboardPanel.module.css';

/** Wait this long after the focus settles before asking the platform. */
export const FETCH_DEBOUNCE_MS = 250;
/** A page fetched this recently is shown again without asking. */
export const CACHE_MS = 30_000;

const cache = new Map<string, { at: number; page: LeaderboardPage }>();
const cacheKey = (id: string, period: LeaderboardPeriod | null) => `${id}|${period ?? ''}`;

/** Forget every fetched page (a player signed in or out, a game ended). */
export function clearLeaderboardCache(): void {
  cache.clear();
}

// The periods of the leaderboard on screen in the launch-options picker,
// where LB / RB switch them: the bottom bar shows the hint only then.
const [switchablePeriods, setSwitchablePeriods] = createSignal(0);
export const leaderboardPeriodsSwitchable = () => switchablePeriods() > 1;

/**
 * A SideQuest platform leaderboard on the right of the main screen: the
 * focused launch option's in the picker, else the game's first (see
 * `leaderboardToShow`). Hidden without player sign-in, for options without
 * one, and whenever the platform can't be reached.
 */
export default function LeaderboardPanel() {
  const [state, actions] = useLauncherStore();
  const id = createMemo(() =>
    state.player.enabled
      ? leaderboardToShow(
          actions.currentGame(),
          actions.currentLaunchTiles(),
          state.launchPickerOpen,
          state.selectedLaunchOptionIndex,
        )
      : null,
  );
  // null: the leaderboard's first enabled period, as the platform picks it.
  const [period, setPeriod] = createSignal<LeaderboardPeriod | null>(null);
  const [page, setPage] = createSignal<LeaderboardPage | null>(null);
  const [reload, setReload] = createSignal(0);

  // The panel is mounted again whenever the main screen comes back (after a
  // game, the idle slideshow, a lock): scores may have changed meanwhile.
  onMount(clearLeaderboardCache);

  createEffect(on(id, () => setPeriod(null), { defer: true }));
  createEffect(
    on(
      () => state.launchPickerOpen,
      (open) => !open && setPeriod(null),
      { defer: true },
    ),
  );
  createEffect(
    on(
      () => state.player.info?.id ?? null,
      () => {
        clearLeaderboardCache();
        setReload((n) => n + 1);
      },
      { defer: true },
    ),
  );

  let timer: ReturnType<typeof setTimeout> | undefined;
  let seq = 0;
  createEffect(() => {
    const board = id();
    const wanted = period();
    reload();
    clearTimeout(timer);
    const request = ++seq;
    if (!board) {
      setPage(null);
      return;
    }
    const hit = cache.get(cacheKey(board, wanted));
    if (hit && Date.now() - hit.at < CACHE_MS) {
      setPage(hit.page);
      return;
    }
    // Keep the rows of the same leaderboard while switching its period.
    setPage((current) => (current?.leaderboard.id === board ? current : null));
    timer = setTimeout(async () => {
      try {
        const fetched = await invoke<LeaderboardPage>('get_leaderboard', {
          id: board,
          period: wanted,
        });
        const at = Date.now();
        cache.set(cacheKey(board, wanted), { at, page: fetched });
        cache.set(cacheKey(board, fetched.period), { at, page: fetched });
        if (request === seq) setPage(fetched);
      } catch (err) {
        log.debug(`leaderboard ${board} unavailable: ${JSON.stringify(err)}`);
        if (request === seq) setPage(null);
      }
    }, FETCH_DEBOUNCE_MS);
  });
  onCleanup(() => clearTimeout(timer));

  createEffect(() =>
    setSwitchablePeriods(state.launchPickerOpen ? (page()?.leaderboard.periods.length ?? 0) : 0),
  );
  onCleanup(() => setSwitchablePeriods(0));

  onMount(() => {
    const unsubscribe = subscribe('leaderboard_input', (dir) => {
      const current = page();
      if (!current || !state.launchPickerOpen) return;
      setPeriod(cyclePeriod(current.leaderboard.periods, current.period, dir));
    });
    onCleanup(unsubscribe);
  });

  const score = (value: number) => {
    const p = page();
    return p ? formatScore(value, p.leaderboard, locale()) : '';
  };

  return (
    <Show when={page()}>
      {(p) => (
        <section class={s.panel} aria-label={t('leaderboard.title')} data-testid="leaderboard">
          <header class={s.header}>
            <span class={s.heading}>
              <Trophy size={13} />
              {t('leaderboard.title')}
            </span>
            <span class={s.name}>{p().leaderboard.name}</span>
          </header>

          <Show when={p().leaderboard.periods.length > 1}>
            <div class={s.periods}>
              <For each={p().leaderboard.periods}>
                {(each) => (
                  <span
                    class={s.period}
                    classList={{ [s.active]: each === p().period }}
                    aria-current={each === p().period}
                    data-testid="leaderboard-period"
                  >
                    {t(`leaderboard.period.${each}`)}
                  </span>
                )}
              </For>
            </div>
          </Show>

          <Show
            when={p().entries.length > 0}
            fallback={<p class={s.empty}>{t('leaderboard.empty')}</p>}
          >
            <ol class={s.rows}>
              <For each={p().entries}>
                {(entry) => (
                  <li class={s.row} classList={{ [s.me]: entry.me }}>
                    <span class={s.rank} classList={{ [s.podium]: entry.rank <= 3 }}>
                      {entry.rank}
                    </span>
                    <span class={s.player}>{entry.name}</span>
                    <span class={s.score}>{score(entry.score)}</span>
                  </li>
                )}
              </For>
            </ol>
          </Show>

          <Show when={!p().entries.some((e) => e.me) && p().me}>
            {(me) => (
              <div class={`${s.row} ${s.me} ${s.you}`} data-testid="leaderboard-you">
                <span class={s.rank}>#{me().rank}</span>
                <span class={s.player}>{t('leaderboard.you')}</span>
                <span class={s.score}>{score(me().score)}</span>
              </div>
            )}
          </Show>
        </section>
      )}
    </Show>
  );
}
