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
  it("keeps to the options a category lists, in the category's order", () => {
    const game = makeGame({
      launchOptions: [
        launchOption({ label: 'Play' }),
        launchOption({ label: 'Alcatraz' }),
        launchOption({ label: 'London' }),
      ],
    });
    const labels = (shown?: number[]) =>
      launchTiles(game, DEFAULT_PLAYER_STATE, shown).map((tile) => tile.option.label);
    expect(labels()).toEqual(['Play', 'Alcatraz', 'London']);
    expect(labels([2, 1])).toEqual(['London', 'Alcatraz']);
    expect(launchTiles(game, DEFAULT_PLAYER_STATE, [1])[0].optionIndex).toBe(1);
    expect(labels([7])).toEqual([]);
  });

  it('hides personal-save on a station without personal saves', () => {
    const tiles = launchTiles(game, DEFAULT_PLAYER_STATE);
    expect(tiles.map((t) => t.optionIndex)).toEqual([0, 2]);
  });

  it('is one tile per option, without personal-save for guests', () => {
    const tiles = launchTiles(game, { ...DEFAULT_PLAYER_STATE, personalSaves: true });
    expect(tiles.map((t) => [t.optionIndex, t.slot, t.signIn])).toEqual([
      [0, null, false],
      [2, null, false],
    ]);
  });

  it('keeps the sign-in tile when a guest would have nothing else to start', () => {
    const on = { ...DEFAULT_PLAYER_STATE, personalSaves: true };
    const tiles = launchTiles(game, on, [1]);
    expect(tiles.map((t) => [t.optionIndex, t.slot, t.signIn])).toEqual([[1, null, true]]);
  });

  it("offers the player's own save, or the sign-in", () => {
    const starts = makeGame({
      id: 'neon',
      launchOptions: [
        launchOption({ save: 'own' }),
        launchOption({ save: 'new' }),
        launchOption({ save: 'preset', label: '100 %' }),
      ],
    });
    const on = { ...DEFAULT_PLAYER_STATE, personalSaves: true };
    const shape = (p: Parameters<typeof launchTiles>[1], g = starts) =>
      launchTiles(g, p).map((t) => [t.optionIndex, t.signIn, t.filled]);
    expect(shape(DEFAULT_PLAYER_STATE)).toEqual([
      [1, false, false],
      [2, false, false],
    ]);
    expect(shape(on)[0]).toEqual([0, true, false]);
    const info = { id: 'u1', name: 'Ada', image: null };
    expect(shape({ ...on, info })[0]).toEqual([0, false, false]);
    const saves = [{ game: 'neon', slot: 1, updatedAt: 't' }];
    expect(shape({ ...on, info, saves })[0]).toEqual([0, false, true]);
    // Never a game without any way to start it.
    const only = makeGame({ id: 'neon', launchOptions: [launchOption({ save: 'own' })] });
    expect(shape(DEFAULT_PLAYER_STATE, only)).toEqual([[0, false, false]]);
  });

  it("expands personal-save into the player's three slots", () => {
    const tiles = launchTiles(game, {
      enabled: true,
      personalSaves: true,
      info: { id: 'u1', name: 'Ada', image: null },
      saves: [
        { game: 'ico', slot: 3, updatedAt: 't3' },
        { game: 'ico', slot: 1, updatedAt: null },
        { game: 'other', slot: 2, updatedAt: 'x' },
      ],
    });
    // The player's slots come first, whatever the option's place.
    expect(tiles.map((t) => [t.optionIndex, t.slot, t.filled, t.savedAt])).toEqual([
      [1, 1, true, null],
      [1, 2, false, null],
      [1, 3, true, 't3'],
      [0, null, false, null],
      [2, null, false, null],
    ]);
    expect(tiles.some((t) => t.signIn)).toBe(false);
  });

  it('asks guests to sign in first where the option says so', () => {
    const challenge = makeGame({
      id: 'race',
      launchOptions: [
        launchOption({ label: 'Free run' }),
        launchOption({ label: 'Time trial', leaderboard: 'board-1', signIn: 'suggested' }),
        launchOption({ label: 'Tournament', signIn: 'required' }),
        launchOption({ label: 'Practice', signIn: 'optional' }),
      ],
    });
    const firsts = (p: Parameters<typeof launchTiles>[1]) =>
      launchTiles(challenge, p).map((t) => t.signInFirst);
    const guest = { ...DEFAULT_PLAYER_STATE, enabled: true };
    expect(firsts(guest)).toEqual([null, 'suggested', 'required', null]);
    // Nobody to ask once somebody is signed in, nor where nobody can sign in.
    expect(firsts({ ...guest, info: { id: 'u1', name: 'Ada', image: null } })).toEqual([
      null,
      null,
      null,
      null,
    ]);
    expect(firsts(DEFAULT_PLAYER_STATE)).toEqual([null, null, null, null]);
  });

  it('keeps the own-save sign-in tile as it is', () => {
    const own = makeGame({
      id: 'neon',
      launchOptions: [launchOption({ save: 'own', signIn: 'required' })],
    });
    const [tile] = launchTiles(own, {
      ...DEFAULT_PLAYER_STATE,
      enabled: true,
      personalSaves: true,
    });
    expect([tile?.signIn, tile?.signInFirst]).toEqual([true, null]);
  });
});
