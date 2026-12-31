// SPDX-License-Identifier: GPL-3.0-or-later
import { For, Show } from 'solid-js';
import { locale, t } from '../i18n';
import { formatScore, type LeaderboardPage } from '../lib/leaderboard';
import s from './LeaderboardTable.module.css';

/** The periods of a leaderboard, the one on screen marked. */
export function LeaderboardPeriods(props: { page: LeaderboardPage }) {
  return (
    <div class={s.periods}>
      <For each={props.page.leaderboard.periods}>
        {(each) => (
          <span
            class={s.period}
            classList={{ [s.active]: each === props.page.period }}
            aria-current={each === props.page.period}
            data-testid="leaderboard-period"
          >
            {t(`leaderboard.period.${each}`)}
          </span>
        )}
      </For>
    </div>
  );
}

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

/** The best scores, and below them the player's own when it isn't among them. */
export default function LeaderboardTable(props: { page: LeaderboardPage }) {
  const score = (value: number) => formatScore(value, props.page.leaderboard, locale());
  return (
    <>
      <Show
        when={props.page.entries.length > 0}
        fallback={<p class={s.empty}>{t('leaderboard.empty')}</p>}
      >
        <ol class={s.rows}>
          <For each={props.page.entries}>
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

      <Show when={!props.page.entries.some((e) => e.me) && props.page.me}>
        {(me) => (
          <div class={`${s.row} ${s.me} ${s.you}`} data-testid="leaderboard-you">
            <span class={s.rank}>#{me().rank}</span>
            <span class={s.player}>{t('leaderboard.you')}</span>
            <Score text={score(me().score)} detail={me().detail} />
          </div>
        )}
      </Show>
    </>
  );
}
