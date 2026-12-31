// SPDX-License-Identifier: GPL-3.0-or-later
import { Trophy } from 'lucide-solid';
import { createEffect, createMemo, createSignal, onCleanup, onMount, Show } from 'solid-js';
import { clearLeaderboardCache, useLeaderboardPage } from '../hooks/useLeaderboardPage';
import { t } from '../i18n';
import { subscribe } from '../lib/eventBus';
import { leaderboardToShow } from '../lib/leaderboard';
import { useLauncherStore } from '../store';
import ControlHint from './ControlHint';
import s from './LeaderboardPanel.module.css';
import LeaderboardTable, { LeaderboardPeriods } from './LeaderboardTable';

// The periods of the leaderboard on screen in the launch-options picker,
// where LB / RB switch them: the bottom bar shows the hint only then.
const [switchablePeriods, setSwitchablePeriods] = createSignal(0);
export const leaderboardPeriodsSwitchable = () => switchablePeriods() > 1;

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
  // The panel is mounted again whenever the main screen comes back (after a
  // game, the idle slideshow, a lock): scores may have changed meanwhile.
  onMount(clearLeaderboardCache);

  const { page, fetching, switchPeriod } = useLeaderboardPage(id, () => state.player.info?.id);

  createEffect(() =>
    setSwitchablePeriods(state.launchPickerOpen ? (page()?.leaderboard.periods.length ?? 0) : 0),
  );
  onCleanup(() => setSwitchablePeriods(0));

  onMount(() => onCleanup(subscribe('leaderboard_input', switchPeriod)));

  // A panel or dialog covers the leaderboard: nobody is reading it.
  const covered = () => state.view !== 'main' || state.launchingGame !== null;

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
              <LeaderboardPeriods page={p()} />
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
                  onAnimationEnd={() => !fetching() && switchPeriod('next')}
                />
              </Show>
            </div>
          </Show>

          <LeaderboardTable page={p()} />
        </section>
      )}
    </Show>
  );
}
