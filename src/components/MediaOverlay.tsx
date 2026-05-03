// SPDX-License-Identifier: GPL-3.0-or-later
import { ChevronLeft, ChevronRight } from 'lucide-solid';
import { createMemo, For, Show } from 'solid-js';
import { useLauncherStore } from '../store';
import s from './MediaOverlay.module.css';

export default function MediaOverlay() {
  const [state] = useLauncherStore();

  const currentGame = createMemo(() => {
    const filtered =
      state.onlyGameId !== null
        ? state.games.filter((g) => g.id === state.onlyGameId)
        : state.games.filter((g) => g.categoryId === state.selectedCategoryId);
    return filtered[state.selectedGameIndex];
  });

  const screenshots = createMemo(() => currentGame()?.screenshotUrls ?? []);
  const currentUrl = createMemo(() => screenshots()[state.selectedScreenshotIndex] ?? null);

  return (
    <div class={s.overlay}>
      <div class={s.mainArea}>
        <div class={s.navArrow}>
          <Show when={screenshots().length > 1}>
            <ChevronLeft size={36} />
          </Show>
        </div>

        <div class={s.mediaDisplay}>
          <Show when={currentUrl()}>
            {(url) => <img src={url()} class={s.mediaImage} alt="" draggable={false} />}
          </Show>
        </div>

        <div class={s.navArrow}>
          <Show when={screenshots().length > 1}>
            <ChevronRight size={36} />
          </Show>
        </div>
      </div>

      <Show when={screenshots().length > 1}>
        <div class={s.bottomRow}>
          <div class={s.thumbnails}>
            <For each={screenshots()}>
              {(url, i) => (
                <div
                  class={s.thumb}
                  classList={{
                    [s.thumbActive]: i() === state.selectedScreenshotIndex,
                  }}
                >
                  <img src={url} alt="" draggable={false} />
                </div>
              )}
            </For>
          </div>
        </div>
      </Show>
    </div>
  );
}
