// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from 'vitest';
import { launchOption, makeGame } from '../test-utils';
import { DEFAULT_PLAYER_STATE } from '../types';
import { launchTiles } from './launchTiles';
import { cyclePeriod, formatScore, formatTime, leaderboardToShow } from './leaderboard';

const game = makeGame({
  launchOptions: [
    launchOption({ label: 'Story' }),
    launchOption({ label: 'Time trial', leaderboard: 'lb-trial' }),
    launchOption({ label: 'Arcade', leaderboard: 'lb-arcade' }),
  ],
});
const tiles = launchTiles(game, DEFAULT_PLAYER_STATE);

describe('leaderboardToShow', () => {
  it("shows the game's first leaderboard while the picker is closed", () => {
    expect(leaderboardToShow(game, tiles, false, 0)).toBe('lb-trial');
    expect(leaderboardToShow(makeGame(), [], false, 0)).toBeNull();
    expect(leaderboardToShow(undefined, [], false, 0)).toBeNull();
  });

  it('shows the first leaderboard among the options on offer', () => {
    const arcadeOnly = launchTiles(game, DEFAULT_PLAYER_STATE, [0, 2]);
    expect(leaderboardToShow(game, arcadeOnly, false, 0)).toBe('lb-arcade');
    expect(
      leaderboardToShow(game, launchTiles(game, DEFAULT_PLAYER_STATE, [0]), false, 0),
    ).toBeNull();
  });

  it('follows the focused option in the picker, and hides on one without', () => {
    expect(leaderboardToShow(game, tiles, true, 0)).toBeNull();
    expect(leaderboardToShow(game, tiles, true, 1)).toBe('lb-trial');
    expect(leaderboardToShow(game, tiles, true, 2)).toBe('lb-arcade');
    expect(leaderboardToShow(game, tiles, true, 9)).toBeNull();
  });
});

describe('cyclePeriod', () => {
  it('walks the enabled periods and wraps around', () => {
    const all = ['day', 'month', 'year', 'all'] as const;
    expect(cyclePeriod([...all], null, 'next')).toBe('month');
    expect(cyclePeriod([...all], 'all', 'next')).toBe('day');
    expect(cyclePeriod([...all], 'day', 'prev')).toBe('all');
    expect(cyclePeriod(['month', 'all'], 'month', 'next')).toBe('all');
    expect(cyclePeriod(['month', 'all'], 'day', 'next')).toBe('all');
    expect(cyclePeriod(['all'], 'all', 'next')).toBe('all');
    expect(cyclePeriod([], 'all', 'next')).toBe('all');
  });
});

describe('formatTime', () => {
  it('reads minutes and seconds, hours past an hour', () => {
    expect(formatTime(83_456, 3)).toBe('1:23.456');
    expect(formatTime(83_456, 2)).toBe('1:23.45');
    expect(formatTime(83_456, 0)).toBe('1:23');
    expect(formatTime(5_000, 1)).toBe('0:05.0');
    expect(formatTime(3_723_004, 3)).toBe('1:02:03.004');
    expect(formatTime(-1_500, 1)).toBe('-0:01.5');
  });

  it('never rounds a time up to a better-looking one', () => {
    expect(formatTime(59_999, 0)).toBe('0:59');
    expect(formatTime(59_999, 2)).toBe('0:59.99');
  });
});

describe('formatScore', () => {
  it('formats numbers in the locale with the unit', () => {
    const board = { format: 'number' as const, decimals: 0, unit: 'pts' };
    expect(formatScore(12345, board, 'en')).toBe('12,345 pts');
    expect(formatScore(12345, { ...board, unit: '' }, 'de')).toBe('12.345');
    expect(formatScore(2.5, { ...board, decimals: 2, unit: null }, 'en')).toBe('2.50');
  });

  it('formats times from milliseconds', () => {
    expect(formatScore(83_456, { format: 'time', decimals: 3, unit: 's' }, 'en')).toBe('1:23.456');
  });
});
