// SPDX-License-Identifier: GPL-3.0-or-later
import cx from 'clsx';
import { createMemo, For, Show } from 'solid-js';
import { useLauncherStore } from '../store';
import s from './GameCarousel.module.css';

export default function GameCarousel() {
  const [state, actions] = useLauncherStore();

  const filteredGames = createMemo(() => {
    if (state.onlyGameId !== null) return state.games.filter((g) => g.id === state.onlyGameId);
    return state.games.filter((g) => g.categoryId === state.selectedCategoryId);
  });

  const translateX = createMemo(() => {
    const idx = state.selectedGameIndex;
    return `calc(50% - ${idx} * (var(--carousel-cover-w) + 1rem) - var(--carousel-cover-w) / 2)`;
  });

  // In only-game mode the launcher is locked to a single game and the
  // carousel + category strip add nothing useful, so the whole section is
  // suppressed (the game's info panel still renders).
  return (
    <Show when={state.onlyGameId === null}>
      <section class={s.carouselSection}>
        {/* Category tabs are suppressed when a category is locked — the
            launcher behaves as if only that category exists, so showing
            the others would be misleading. The selectedCategoryId is
            pinned to the locked id by setLockedCategoryId, so the
            carousel's filter still resolves to the right slice. */}
        <Show when={state.lockedCategoryId === null}>
          <nav class={s.categoryTabs}>
            <For each={state.categories}>
              {(cat) => (
                <button
                  type="button"
                  class={cx(s.categoryTab, {
                    [s.active]: state.selectedCategoryId === cat.id,
                  })}
                  aria-pressed={state.selectedCategoryId === cat.id}
                  onClick={() => actions.setSelectedCategory(cat.id)}
                >
                  {cat.label}
                </button>
              )}
            </For>
          </nav>
        </Show>

        {/* Carousel */}
        <div class={s.carouselViewport}>
          <div class={s.carouselTrack} style={{ transform: `translateX(${translateX()})` }}>
            <For each={filteredGames()}>
              {(game, i) => (
                <button
                  type="button"
                  class={cx(s.carouselItem, {
                    [s.selected]: i() === state.selectedGameIndex,
                  })}
                  onClick={() => actions.setSelectedGameIndex(i())}
                  aria-label={game.title}
                >
                  <img
                    src={game.coverUrl ?? '/default-cover.png'}
                    alt={game.title}
                    loading="lazy"
                  />
                </button>
              )}
            </For>
          </div>
        </div>
      </section>
    </Show>
  );
}
