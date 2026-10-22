// SPDX-License-Identifier: GPL-3.0-or-later
import { createMemo, For, Show } from 'solid-js';
import { t } from '../i18n';
import type { Game, LaunchOption } from '../types';
import s from './LaunchOptionsPicker.module.css';

interface Props {
  game: Game;
  selectedIndex: number;
  /** Mouse / touch: launch the clicked option. */
  onLaunch: (index: number) => void;
}

export function launchOptionLabel(option: LaunchOption, index: number): string {
  return option.label ?? t('launchOptions.optionFallback', { n: String(index + 1) });
}

/**
 * Secondary carousel of a game's launch options, shown over the game
 * carousel when the game has more than one. Input is routed by
 * `dispatchAction` (left/right, A, B / up); this component only renders.
 */
export default function LaunchOptionsPicker(props: Props) {
  const focused = createMemo(() => props.game.launchOptions[props.selectedIndex]);

  const translateX = createMemo(
    () =>
      `calc(50% - ${props.selectedIndex} * (var(--carousel-cover-w) + 1rem) - var(--carousel-cover-w) / 2)`,
  );

  return (
    <section class={s.picker} aria-label={t('launchOptions.title')}>
      <header class={s.header}>
        <span class={s.heading}>{t('launchOptions.title')}</span>
        <span class={s.gameTitle}>{props.game.title}</span>
      </header>

      <div class={s.viewport}>
        <div class={s.track} style={{ transform: `translateX(${translateX()})` }}>
          <For each={props.game.launchOptions}>
            {(option, i) => (
              <button
                type="button"
                class={s.tile}
                classList={{ [s.selected]: i() === props.selectedIndex }}
                aria-current={i() === props.selectedIndex}
                onClick={() => props.onLaunch(i())}
              >
                <Show
                  when={option.imageUrl ?? props.game.coverUrl}
                  fallback={
                    <span class={s.tileNumber} aria-hidden="true">
                      {i() + 1}
                    </span>
                  }
                >
                  {(src) => <img src={src()} alt="" loading="lazy" />}
                </Show>
                <span class={s.tileLabel}>{launchOptionLabel(option, i())}</span>
              </button>
            )}
          </For>
        </div>
      </div>

      <div class={s.details}>
        <Show when={focused()}>
          {(option) => (
            <Show when={option().description}>
              {(text) => <p class={s.description}>{text()}</p>}
            </Show>
          )}
        </Show>
      </div>
    </section>
  );
}
