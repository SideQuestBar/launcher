// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from 'vitest';
import type { LauncherState } from '../store';
import { DEFAULT_PLAYER_STATE, type Game } from '../types';
import { describeActivity } from './uiActivity';

const NO_SLIDE = { gameId: null, image: null };

const state = (patch: Partial<LauncherState> = {}) =>
  ({
    view: 'main',
    selectedCategoryId: 'arcade',
    selectedScreenshotIndex: 0,
    launchPickerOpen: false,
    launchingGame: null,
    launching: false,
    gameRunning: false,
    runningGameId: null,
    ingameMenuActive: false,
    locked: false,
    idleActive: false,
    player: DEFAULT_PLAYER_STATE,
    ...patch,
  }) as LauncherState;

describe('describeActivity', () => {
  it('names the view, the game and the category', () => {
    expect(describeActivity(state(), 'celeste', NO_SLIDE)).toBe('main: celeste, category arcade');
    expect(
      describeActivity(state({ view: 'loading', selectedCategoryId: '' }), undefined, NO_SLIDE),
    ).toBe('loading: no game');
  });

  it('names the picture of the slideshow, not the game selected behind it', () => {
    const slide = { gameId: 'hk', image: 'game-asset://games/hk/screenshots/2.jpg?thumb=512' };
    expect(describeActivity(state({ idleActive: true }), 'celeste', slide)).toBe(
      'slideshow: hk (2.jpg)',
    );
    expect(describeActivity(state({ idleActive: true }), 'celeste', NO_SLIDE)).toBe(
      'slideshow: no game',
    );
  });

  it('adds whatever else is up', () => {
    const busy = state({
      view: 'playing',
      launchingGame: { id: 'celeste' } as Game,
      launching: true,
      gameRunning: true,
      runningGameId: 'celeste',
      ingameMenuActive: true,
      locked: true,
    });
    expect(describeActivity(busy, 'celeste', NO_SLIDE)).toBe(
      'playing: celeste, category arcade, countdown for celeste, launching, running celeste, in-game menu open, locked',
    );
    expect(
      describeActivity(state({ view: 'media', selectedScreenshotIndex: 2 }), 'hk', NO_SLIDE),
    ).toContain('screenshot 3');
  });

  it('never names the signed-in player', () => {
    const text = describeActivity(
      state({
        player: {
          ...DEFAULT_PLAYER_STATE,
          info: { id: 'u1', name: 'madeline', image: null },
        },
      }),
      'celeste',
      NO_SLIDE,
    );
    expect(text).toContain('player signed in');
    expect(text).not.toContain('madeline');
  });
});
