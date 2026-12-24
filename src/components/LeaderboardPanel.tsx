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
import { type LeaderboardAction, subscribe } from '../lib/eventBus';
import {
  cyclePeriod,
  formatScore,
  type LeaderboardPage,
  type LeaderboardPeriod,
  leaderboardToShow,
} from '../lib/leaderboard';
import { log } from '../lib/log';
import { countUsage } from '../lib/usage';
import { useLauncherStore } from '../store';
import ControlHint from './ControlHint';
import s from './LeaderboardPanel.module.css';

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

/** Forget every fetched page (a game ended). */
export function clearLeaderboardCache(): void {
  cache.clear();
}

// The periods of the leaderboard on screen in the launch-options picker,
// where LB / RB switch them: the bottom bar shows the hint only then.
const [switchablePeriods, setSwitchablePeriods] = createSignal(0);
export const leaderboardPeriodsSwitchable = () => switchablePeriods() > 1;

/** A score, and in parentheses what the game says about the run. */
function Score(props: { text: string; detail?: string | null }) {
  return (
    <span class={s.score}>
      {props.text}
      <Show when={props.detail}>
        <span class={s.detail}>
          (<span class={s.detailText}>{props.detail}</span>)
        </span>
      </Show>
    </span>
  );
}

/**
 * A SideQuest platform leaderboard on the right of the main screen: the
 * focused launch option's in the picker, else the game's first (see
 * `leaderboardToShow`). Hidden without player sign-in, for options without
 * one, and whenever the platform can't be reached.
 *
 * The periods take turns: the progress bar's CSS animation is the clock, and
 * its end shows the next one, so bar and switch can't drift apart.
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
  const playerId = createMemo(() => state.player.info?.id);
  // null: the leaderboard's first enabled period, as the platform picks it.
  const [period, setPeriod] = createSignal<LeaderboardPeriod | null>(null);
  const [page, setPage] = createSignal<LeaderboardPage | null>(null);
  const [reload, setReload] = createSignal(0);

  // The panel is mounted again whenever the main screen comes back (after a
  // game, the idle slideshow, a lock): scores may have changed meanwhile.
  onMount(clearLeaderboardCache);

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
        setPage(fetched);
      } catch (err) {
        log.debug(`leaderboard ${board} unavailable: ${JSON.stringify(err)}`);
        if (request !== seq) return;
        fetching = false;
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

  createEffect(() =>
    setSwitchablePeriods(state.launchPickerOpen ? (page()?.leaderboard.periods.length ?? 0) : 0),
  );
  onCleanup(() => setSwitchablePeriods(0));

  const switchPeriod = (dir: LeaderboardAction) => {
    const current = page();
    if (!current) return;
    // From the period asked for, not the one on screen: quick presses add up
    // while a page is still loading.
    const next = cyclePeriod(current.leaderboard.periods, period() ?? current.period, dir);
    if (next !== (period() ?? current.period)) countUsage('leaderboard_period');
    setPeriod(next);
  };
  onMount(() => onCleanup(subscribe('leaderboard_input', switchPeriod)));

  // A panel or dialog covers the leaderboard: nobody is reading it.
  const covered = () => state.view !== 'main' || state.launchingGame !== null;

  const score = (value: number) => {
    const p = page();
    return p ? formatScore(value, p.leaderboard, locale()) : '';
  };

  const hasDetails = () => {
    const p = page();
    return !!p && (p.entries.some((e) => e.detail) || !!p.me?.detail);
  };

  return (
    <Show when={page()}>
      {(p) => (
        <section
          class={s.panel}
          classList={{ [s.wide]: hasDetails() }}
          aria-label={t('leaderboard.title')}
          data-testid="leaderboard"
        >
          <header class={s.header}>
            <span class={s.heading}>
              <Trophy size={13} />
              {t('leaderboard.title')}
            </span>
            <span class={s.name}>{p().leaderboard.name}</span>
          </header>

          <Show when={p().leaderboard.periods.length > 1}>
            <div class={s.switcher}>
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
              <span class={s.switchHint}>
                <ControlHint controls="rs-press" />
              </span>
            </div>
            <div class={s.progress} aria-hidden="true">
              {/* Keyed: every page shown starts a new bar. */}
              <Show when={page()} keyed>
                <div
                  class={s.progressBar}
                  classList={{ [s.paused]: covered() }}
                  data-testid="leaderboard-progress"
                  onAnimationEnd={() => !fetching && switchPeriod('next')}
                />
              </Show>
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
                    <Score text={score(entry.score)} detail={entry.detail} />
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
                <Score text={score(me().score)} detail={me().detail} />
              </div>
            )}
          </Show>
        </section>
      )}
    </Show>
  );
}
