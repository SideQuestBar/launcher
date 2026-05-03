import cx from 'clsx';
import { createMemo, For, Show } from 'solid-js';
import { useLauncherStore } from '../store';
import s from './GameCarousel.module.css';

export default function GameCarousel() {
  const [state, actions] = useLauncherStore();

  const filteredGames = createMemo(() => {
    if (state.onlyGameId !== null)
      return state.games.filter((g) => g.id === state.onlyGameId);
    return state.games.filter((g) => g.categoryId === state.selectedCategoryId);
  });

  const translateX = createMemo(() => {
    const idx = state.selectedGameIndex;
    return `calc(50% - ${idx} * (var(--carousel-cover-w) + 1rem) - var(--carousel-cover-w) / 2)`;
  });

  return (
    <section class={s.carouselSection}>
      {/* Category tabs — hidden in only-game mode */}
      <Show when={state.onlyGameId === null}>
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
        <div
          class={s.carouselTrack}
          style={{ transform: `translateX(${translateX()})` }}
        >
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
  );
}
