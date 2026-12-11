// SPDX-License-Identifier: GPL-3.0-or-later
import { type Accessor, createMemo, createSignal, onCleanup } from 'solid-js';
import { firstVisible, type TileMetrics, visibleTiles } from '../lib/carouselWindow';

const rem = (style: CSSStyleDeclaration, name: string) =>
  Number.parseFloat(style.getPropertyValue(name)) || 0;

/** How many tiles fit in `viewport`, from the tile sizes App.css defines in rem. */
function measure(viewport: HTMLElement): number {
  const rootPx = Number.parseFloat(getComputedStyle(document.documentElement).fontSize) || 16;
  const style = getComputedStyle(viewport);
  const metrics: TileMetrics = {
    tile: rem(style, '--tile'),
    selected: rem(style, '--tile-selected'),
    gap: rem(style, '--tile-gap'),
    pageX: rem(style, '--page-x'),
  };
  return visibleTiles(viewport.clientWidth / rootPx, metrics);
}

/**
 * The scroll position of a tile row, as the index of its leftmost visible
 * tile (see `lib/carouselWindow`). `ref` goes on the row's viewport element.
 */
export function useCarouselWindow(
  selected: Accessor<number>,
  total: Accessor<number>,
): { ref: (el: HTMLElement) => void; first: Accessor<number> } {
  const [visible, setVisible] = createSignal(Number.POSITIVE_INFINITY);
  let observer: ResizeObserver | undefined;
  const ref = (el: HTMLElement) => {
    observer?.disconnect();
    const update = () => setVisible(measure(el));
    if (typeof ResizeObserver === 'function') {
      observer = new ResizeObserver(update);
      observer.observe(el);
    }
    queueMicrotask(update);
  };
  onCleanup(() => observer?.disconnect());
  const first = createMemo<number>(
    (previous) => firstVisible(previous, selected(), visible(), total()),
    0,
  );
  return { ref, first };
}
