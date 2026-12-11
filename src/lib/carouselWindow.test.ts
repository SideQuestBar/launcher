// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from 'vitest';
import { firstVisible, visibleTiles } from './carouselWindow';

const metrics = { tile: 9.5, selected: 12.5, gap: 0.9, pageX: 3 };

describe('visibleTiles', () => {
  it('counts the tiles between the page margins, the selected one being wider', () => {
    // 120rem wide: 114 between the margins, 3 of it for the selected tile's
    // extra width, and 10 tiles of 9.5 with 9 gaps of 0.9 need 103.1.
    expect(visibleTiles(120, metrics)).toBe(10);
    expect(visibleTiles(60, metrics)).toBe(4);
  });

  it('always shows at least the selected tile', () => {
    expect(visibleTiles(10, metrics)).toBe(1);
  });

  it('fits everything while the row has no width yet', () => {
    expect(visibleTiles(0, metrics)).toBe(Number.POSITIVE_INFINITY);
  });
});

describe('firstVisible', () => {
  it('does not scroll while the selection moves inside the row', () => {
    for (let selected = 0; selected < 10; selected++) {
      expect(firstVisible(0, selected, 10, 64)).toBe(0);
    }
  });

  it('scrolls by one tile when the selection passes the right end', () => {
    expect(firstVisible(0, 10, 10, 64)).toBe(1);
    expect(firstVisible(1, 11, 10, 64)).toBe(2);
  });

  it('keeps the row where it is when coming back, until the left end is passed', () => {
    expect(firstVisible(5, 9, 10, 64)).toBe(5);
    expect(firstVisible(5, 5, 10, 64)).toBe(5);
    expect(firstVisible(5, 4, 10, 64)).toBe(4);
  });

  it('shows a full row with the last game at its right end', () => {
    // Wrapping from the first game to the last.
    expect(firstVisible(0, 63, 10, 64)).toBe(54);
    // And back to the first.
    expect(firstVisible(54, 0, 10, 64)).toBe(0);
  });

  it('never scrolls a row that fits', () => {
    expect(firstVisible(3, 4, 10, 5)).toBe(0);
    expect(firstVisible(0, 2, Number.POSITIVE_INFINITY, 64)).toBe(0);
    expect(firstVisible(2, 0, 10, 0)).toBe(0);
  });

  it('pulls the row back when the list got shorter', () => {
    expect(firstVisible(54, 3, 10, 12)).toBe(2);
  });
});
