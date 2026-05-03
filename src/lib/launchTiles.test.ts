// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from 'vitest';
import { launchOption, makeGame } from '../test-utils';
import { DEFAULT_PLAYER_STATE } from '../types';
import { launchTiles } from './launchTiles';

const game = makeGame({
  id: 'ico',
  launchOptions: [
    launchOption({ label: 'Play', type: 'pcsx2', isoPath: '/g/ico.iso' }),
    launchOption({ type: 'pcsx2', isoPath: '/g/ico.iso', personalSave: true }),
    launchOption({ label: 'Unlocked', type: 'pcsx2', isoPath: '/g/ico.iso' }),
  ],
});

describe('launchTiles', () => {
  it('hides personal-save on a station without personal saves', () => {
    const tiles = launchTiles(game, DEFAULT_PLAYER_STATE);
    expect(tiles.map((t) => t.optionIndex)).toEqual([0, 2]);
  });

  it('is one tile per option, with a sign-in tile for guests', () => {
    const tiles = launchTiles(game, { ...DEFAULT_PLAYER_STATE, personalSaves: true });
    expect(tiles.map((t) => [t.optionIndex, t.slot, t.signIn])).toEqual([
      [0, null, false],
      [1, null, true],
      [2, null, false],
    ]);
  });

  it("expands personal-save into the player's three slots", () => {
    const tiles = launchTiles(game, {
      personalSaves: true,
      info: { id: 'u1', name: 'Ada', image: null },
      saves: [
        { game: 'ico', slot: 3, updatedAt: 't3' },
        { game: 'ico', slot: 1, updatedAt: null },
        { game: 'other', slot: 2, updatedAt: 'x' },
      ],
    });
    expect(tiles.map((t) => [t.optionIndex, t.slot, t.filled, t.savedAt])).toEqual([
      [0, null, false, null],
      [1, 1, true, null],
      [1, 2, false, null],
      [1, 3, true, 't3'],
      [2, null, false, null],
    ]);
    expect(tiles.some((t) => t.signIn)).toBe(false);
  });
});
