// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-07 - store reducers. Renders LauncherStoreProvider once via
// @solidjs/testing-library, then exercises every documented mutation.

import { render } from '@solidjs/testing-library';
import { describe, expect, it } from 'vitest';
import type { Category, Game } from '../types';
import { canShowSlideshow, LauncherStoreProvider, slideshowGames, useLauncherStore } from './index';

const makeGames = (): Game[] => [
  {
    id: 'celeste',
    title: 'Celeste',
    developer: 'Maddy',
    players: '1',
    country: 'CA',
    releaseDate: '2018',
    categoryId: 'arcade',
    screenshotUrls: [],
    launcher: { type: 'steam', appId: 504230 },
    description: ['x'],
  },
  {
    id: 'hk',
    title: 'Hollow Knight',
    developer: 'Team Cherry',
    players: '1',
    country: 'AU',
    releaseDate: '2017',
    categoryId: 'rpg',
    screenshotUrls: ['game-asset://games/hk/s1.jpg', 'game-asset://games/hk/s2.jpg'],
    launcher: { type: 'steam', appId: 367520 },
    description: ['x'],
  },
];

const makeCategories = (): Category[] => [
  { id: 'rpg', label: 'RPG', sortOrder: 1 },
  { id: 'arcade', label: 'Arcade', sortOrder: 0 },
];

// Helper: mount the provider and yank the store handle out via a probe.
function mountStore() {
  let storeRef: ReturnType<typeof useLauncherStore> | undefined;
  function Probe() {
    storeRef = useLauncherStore();
    return null;
  }
  render(() => (
    <LauncherStoreProvider>
      <Probe />
    </LauncherStoreProvider>
  ));
  if (!storeRef) throw new Error('store probe failed');
  return storeRef;
}

describe('LauncherStore reducers', () => {
  it('setData sorts categories by sortOrder and snaps selection to the first', () => {
    const [state, actions] = mountStore();
    actions.setData(makeGames(), makeCategories());
    expect(state.categories.map((c) => c.id)).toEqual(['arcade', 'rpg']);
    expect(state.selectedCategoryId).toBe('arcade');
    expect(state.selectedGameIndex).toBe(0);
  });

  it('navigateCarousel wraps around within the current category', () => {
    const [state, actions] = mountStore();
    actions.setData(
      [
        ...makeGames(),
        {
          id: 'celeste2',
          title: 'Celeste II',
          developer: 'Maddy',
          players: '1',
          country: 'CA',
          releaseDate: '2024',
          categoryId: 'arcade',
          screenshotUrls: [],
          launcher: { type: 'steam', appId: 600000 },
          description: ['x'],
        },
      ],
      makeCategories(),
    );
    // selectedCategoryId is 'arcade'; two arcade games.
    expect(state.selectedGameIndex).toBe(0);
    actions.navigateCarousel('right');
    expect(state.selectedGameIndex).toBe(1);
    actions.navigateCarousel('right'); // wraps
    expect(state.selectedGameIndex).toBe(0);
    actions.navigateCarousel('left'); // wraps the other way
    expect(state.selectedGameIndex).toBe(1);
  });

  it('navigateCategory cycles categories and resets selection', () => {
    const [state, actions] = mountStore();
    actions.setData(makeGames(), makeCategories());
    expect(state.selectedCategoryId).toBe('arcade');
    actions.navigateCategory('next');
    expect(state.selectedCategoryId).toBe('rpg');
    expect(state.selectedGameIndex).toBe(0);
    actions.navigateCategory('next'); // wraps
    expect(state.selectedCategoryId).toBe('arcade');
  });

  it('navigateCategory is a no-op while onlyGameId is set (LOCK)', () => {
    const [state, actions] = mountStore();
    actions.setData(makeGames(), makeCategories());
    actions.setOnlyGameId('celeste');
    actions.navigateCategory('next');
    expect(state.selectedCategoryId).toBe('arcade');
  });

  it('navigateCategory is a no-op while lockedCategoryId is set', () => {
    const [state, actions] = mountStore();
    actions.setData(makeGames(), makeCategories());
    actions.setLockedCategoryId('rpg');
    expect(state.selectedCategoryId).toBe('rpg');
    actions.navigateCategory('next');
    expect(state.selectedCategoryId).toBe('rpg');
  });

  it('selectGameById switches category when needed', () => {
    const [state, actions] = mountStore();
    actions.setData(makeGames(), makeCategories());
    expect(state.selectedCategoryId).toBe('arcade');
    actions.selectGameById('hk');
    expect(state.selectedCategoryId).toBe('rpg');
    // selectedGameIndex is now the position of 'hk' inside the rpg-filtered list.
    expect(state.selectedGameIndex).toBe(0);
  });

  // Regression: the idle slideshow used to be able to hand `selectGameById`
  // a game from a category the operator had locked away over MQTT, and the
  // carousel would happily switch to it - launching included.
  it('selectGameById refuses to leave a locked category', () => {
    const [state, actions] = mountStore();
    actions.setData(makeGames(), makeCategories());
    actions.setLockedCategoryId('rpg');
    actions.selectGameById('celeste'); // arcade - outside the lock
    expect(state.selectedCategoryId).toBe('rpg');
    expect(state.selectedGameIndex).toBe(0);
  });

  it('selectGameById still selects within the locked category', () => {
    const [state, actions] = mountStore();
    actions.setData(makeGames(), makeCategories());
    actions.setLockedCategoryId('rpg');
    actions.selectGameById('hk');
    expect(state.selectedCategoryId).toBe('rpg');
    expect(state.selectedGameIndex).toBe(0);
  });

  it('selectGameById is a partial no-op in only-game mode (just resets screenshot)', () => {
    const [state, actions] = mountStore();
    actions.setData(makeGames(), makeCategories());
    actions.setOnlyGameId('celeste');
    const beforeCat = state.selectedCategoryId;
    actions.selectGameById('hk');
    expect(state.selectedCategoryId).toBe(beforeCat);
    expect(state.selectedScreenshotIndex).toBe(0);
  });

  it('navigateScreenshot wraps within screenshotUrls', () => {
    const [state, actions] = mountStore();
    actions.setData(makeGames(), makeCategories());
    actions.selectGameById('hk');
    expect(state.selectedScreenshotIndex).toBe(0);
    actions.navigateScreenshot('down');
    expect(state.selectedScreenshotIndex).toBe(1);
    actions.navigateScreenshot('down');
    expect(state.selectedScreenshotIndex).toBe(0); // wraps
    actions.navigateScreenshot('up');
    expect(state.selectedScreenshotIndex).toBe(1); // wraps the other way
  });

  it('setLockedCategoryId snaps to that category and resets selection', () => {
    const [state, actions] = mountStore();
    actions.setData(makeGames(), makeCategories());
    actions.setLockedCategoryId('rpg');
    expect(state.lockedCategoryId).toBe('rpg');
    expect(state.selectedCategoryId).toBe('rpg');
    expect(state.selectedGameIndex).toBe(0);
  });

  it('setGameRunning updates both flag and runningGameId', () => {
    const [state, actions] = mountStore();
    actions.setGameRunning(true, 'celeste');
    expect(state.gameRunning).toBe(true);
    expect(state.runningGameId).toBe('celeste');
    actions.setGameRunning(false);
    expect(state.gameRunning).toBe(false);
    expect(state.runningGameId).toBeNull();
  });

  it('adjustControllerCount clamps at 0', () => {
    const [state, actions] = mountStore();
    actions.adjustControllerCount(2);
    expect(state.controllerCount).toBe(2);
    actions.adjustControllerCount(-5);
    expect(state.controllerCount).toBe(0);
  });

  it('slideshowGames spans every category by default', () => {
    const [state, actions] = mountStore();
    actions.setData(makeGames(), makeCategories());
    expect(slideshowGames(state).map((g) => g.id)).toEqual(['celeste', 'hk']);
  });

  it('slideshowGames is scoped to the locked category', () => {
    const [state, actions] = mountStore();
    actions.setData(makeGames(), makeCategories());
    actions.setLockedCategoryId('rpg');
    expect(slideshowGames(state).map((g) => g.id)).toEqual(['hk']);
  });

  it('slideshowGames is scoped to the only-game id', () => {
    const [state, actions] = mountStore();
    actions.setData(makeGames(), makeCategories());
    actions.setOnlyGameId('celeste');
    expect(slideshowGames(state).map((g) => g.id)).toEqual(['celeste']);
  });

  it('canShowSlideshow gates lock, only-game and an empty locked category', () => {
    const [state, actions] = mountStore();
    actions.setData(makeGames(), makeCategories());
    expect(canShowSlideshow(state)).toBe(true);

    actions.setLocked(true);
    expect(canShowSlideshow(state)).toBe(false);
    actions.setLocked(false);

    actions.setOnlyGameId('celeste');
    expect(canShowSlideshow(state)).toBe(false);
    actions.setOnlyGameId(null);

    actions.setLockedCategoryId('rpg');
    expect(canShowSlideshow(state)).toBe(true);
    actions.setData([], makeCategories());
    expect(canShowSlideshow(state)).toBe(false);
  });

  it('exposes window.__APP_STATE__ in DEV', () => {
    mountStore();
    expect((window as unknown as { __APP_STATE__?: unknown }).__APP_STATE__).toBeDefined();
    expect((window as unknown as { __APP_ACTIONS__?: unknown }).__APP_ACTIONS__).toBeDefined();
  });
});
