// SPDX-License-Identifier: GPL-3.0-or-later
import { Star } from 'lucide-solid';
import { createMemo, createSelector, For, Show } from 'solid-js';
import { useCarouselWindow } from '../hooks/useCarouselWindow';
import { switchCategory } from '../lib/dispatchAction';
import { tileImageUrl } from '../lib/media';
import { onlyGame, useLauncherStore } from '../store';
import ControlHint from './ControlHint';
import s from './GameCarousel.module.css';

export default function GameCarousel() {
  const [state, actions] = useLauncherStore();
  const filteredGames = actions.filteredGames;
  const isFavorite = (id: string) =>
    state.player.info !== null && state.player.favorites.includes(id);

  // Only the two tiles whose selection changed re-run, not the whole row.
  const isSelected = createSelector(() => state.selectedGameIndex);

  // The row only scrolls when the selection would leave the screen. Every
  // tile left of the visible ones has the unselected width, so the offset is
  // a plain multiple.
  const row = useCarouselWindow(
    () => state.selectedGameIndex,
    () => filteredGames().length,
  );
  const translateX = createMemo(() => `calc(${-row.first()} * (var(--tile) + var(--tile-gap)))`);

  // In only-game mode the launcher is locked to a single game and the
  // carousel + category strip add nothing useful, so the whole section is
  // suppressed (the game's info panel still renders).
  return (
    <Show when={!onlyGame(state)}>
      <section class={s.carouselSection}>
        {/* Category tabs are suppressed when a category is locked - the
            launcher behaves as if only that category exists, so showing
            the others would be misleading. The selectedCategoryId is
            pinned to the locked id by setLockedCategoryId, so the
            carousel's filter still resolves to the right slice. */}
        <Show when={state.lockedCategoryId === null}>
          <div class={s.categoryBar}>
            <Show when={state.categories.length > 1}>
              <span class={s.bumper}>
                <ControlHint controls="lb" />
              </span>
            </Show>
            <nav class={s.categoryTabs}>
              <For each={state.categories}>
                {(cat) => (
                  <button
                    type="button"
                    class={s.categoryTab}
                    classList={{ [s.active]: state.selectedCategoryId === cat.id }}
                    aria-pressed={state.selectedCategoryId === cat.id}
                    onClick={() => switchCategory(state, () => actions.setSelectedCategory(cat.id))}
                  >
                    {cat.label}
                  </button>
                )}
              </For>
            </nav>
            <Show when={state.categories.length > 1}>
              <span class={s.bumper}>
                <ControlHint controls="rb" />
              </span>
            </Show>
          </div>
        </Show>

        <div class={s.carouselViewport} ref={row.ref}>
          <div class={s.carouselTrack} style={{ transform: `translateX(${translateX()})` }}>
            <For each={filteredGames()}>
              {(game, i) => (
                <button
                  type="button"
                  class={s.carouselItem}
                  classList={{
                    [s.selected]: isSelected(i()),
                    [s.after]: i() > state.selectedGameIndex,
                  }}
                  onClick={() => actions.setSelectedGameIndex(i())}
                  aria-label={game.title}
                >
                  <span class={s.tile}>
                    <img
                      src={game.coverUrl ? tileImageUrl(game.coverUrl) : '/default-cover.png'}
                      alt={game.title}
                      loading="lazy"
                      decoding="async"
                    />
                    <Show when={isFavorite(game.id)}>
                      <span class={s.favorite} data-testid="carousel-favorite">
                        <Star size={16} fill="currentColor" />
                      </span>
                    </Show>
                  </span>
                </button>
              )}
            </For>
          </div>
        </div>
      </section>
    </Show>
  );
}
