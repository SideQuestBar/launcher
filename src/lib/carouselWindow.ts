// SPDX-License-Identifier: GPL-3.0-or-later
/**
 * Which tiles of a carousel row are on screen. The row fills the width and
 * stays put while the selection moves across it; it only scrolls, by as
 * little as possible, when the selection would leave the screen. So the last
 * game sits at the right end of a full row instead of alone on the left.
 */

/** Tile geometry in rem, as App.css defines it (`--tile`, `--tile-selected`, …). */
export interface TileMetrics {
  tile: number;
  selected: number;
  gap: number;
  pageX: number;
}

/**
 * How many tiles fit entirely between the page margins of a row
 * `widthRem` wide, one of them being the wider selected tile. A row that
 * hasn't been measured (no layout yet) fits everything: nothing scrolls.
 */
export function visibleTiles(widthRem: number, m: TileMetrics): number {
  const step = m.tile + m.gap;
  if (!(widthRem > 0) || !(step > 0)) return Number.POSITIVE_INFINITY;
  const room = widthRem - 2 * m.pageX - (m.selected - m.tile) + m.gap;
  return Math.max(1, Math.floor(room / step));
}

/**
 * Index of the leftmost tile on screen, given the previous one: unchanged
 * while `selected` is still visible, otherwise moved just far enough.
 */
export function firstVisible(
  previous: number,
  selected: number,
  visible: number,
  total: number,
): number {
  if (total <= 0 || visible >= total) return 0;
  let first = previous;
  if (selected < first) first = selected;
  else if (selected > first + visible - 1) first = selected - visible + 1;
  return Math.min(Math.max(first, 0), total - visible);
}
