// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from 'vitest';
import { launchOption, makeGame } from '../test-utils';
import { DEFAULT_PLAYER_STATE, type PlayerSave } from '../types';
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
    expect(tiles.map((t) => [t.optionIndex, t.signIn])).toEqual([
      [0, false],
      [2, false],
    ]);
  });

  it('keeps the sign-in tile when a guest would have nothing else to start', () => {
    const on = { ...DEFAULT_PLAYER_STATE, personalSaves: true };
    const tiles = launchTiles(game, on, [1]);
    expect(tiles.map((t) => [t.optionIndex, t.signIn])).toEqual([[1, true]]);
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
    const saves = [{ game: 'neon', updatedAt: 't' }];
    expect(shape({ ...on, info, saves })[0]).toEqual([0, false, true]);
    // Never a game without any way to start it.
    const only = makeGame({ id: 'neon', launchOptions: [launchOption({ save: 'own' })] });
    expect(shape(DEFAULT_PLAYER_STATE, only)).toEqual([[0, false, false]]);
  });

  it("puts the player's one save first, whatever the option's place", () => {
    const ada = {
      ...DEFAULT_PLAYER_STATE,
      enabled: true,
      personalSaves: true,
      info: { id: 'u1', name: 'Ada', image: null },
    };
    const shape = (saves: PlayerSave[]) =>
      launchTiles(game, { ...ada, saves }).map((t) => [
        t.optionIndex,
        t.ownSave,
        t.filled,
        t.savedAt,
      ]);
    expect(
      shape([
        { game: 'other', updatedAt: 'x' },
        { game: 'ico', updatedAt: 't3' },
      ]),
    ).toEqual([
      [1, true, true, 't3'],
      [0, false, false, null],
      [2, false, false, null],
    ]);
    expect(shape([])[0]).toEqual([1, true, false, null]);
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
