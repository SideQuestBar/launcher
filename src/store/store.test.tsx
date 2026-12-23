// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-07 - store reducers. Renders LauncherStoreProvider once via
// @solidjs/testing-library, then exercises every documented mutation.

import { render } from '@solidjs/testing-library';
import { describe, expect, it } from 'vitest';
import { locale, setLocale } from '../i18n';
import { launchOption, makeGame } from '../test-utils';
import { type Category, DEFAULT_UI_CONFIG, type Game } from '../types';
import {
  ALL_GAMES_CATEGORY_ID,
  canShowSlideshow,
  categoryGames,
  FAVORITES_CATEGORY_ID,
  LauncherStoreProvider,
  PREVIEW_CATEGORY_ID,
  shownOptions,
  slideshowGames,
  useLauncherStore,
  withFavorites,
  withPreviews,
} from './index';

const makeGames = (): Game[] => [
  {
    id: 'celeste',
    title: 'Celeste',
    developer: 'Maddy',
    players: '1',
    country: ['CA'],
    releaseDate: '2018',
    screenshotUrls: [],
    launchOptions: [
      {
        label: null,
        description: null,
        imageUrl: null,
        personalSave: false,
        type: 'steam',
        appId: 504230,
      },
    ],
    controllerLayout: {},
    description: ['x'],
  },
  {
    id: 'hk',
    title: 'Hollow Knight',
    developer: 'Team Cherry',
    players: '1',
    country: ['AU'],
    releaseDate: '2017',
    screenshotUrls: ['game-asset://games/hk/s1.jpg', 'game-asset://games/hk/s2.jpg'],
    launchOptions: [
      {
        label: null,
        description: null,
        imageUrl: null,
        personalSave: false,
        type: 'steam',
        appId: 367520,
      },
    ],
    controllerLayout: {},
    description: ['x'],
  },
];

const makeCategories = (): Category[] => [
  { id: 'arcade', label: 'Arcade', gameIds: ['celeste', 'celeste2'] },
  { id: 'rpg', label: 'RPG', gameIds: ['hk'] },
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

describe('LauncherStore categories', () => {
  it('filteredGames follows the category list order and skips unknown ids', () => {
    const [state, actions] = mountStore();
    actions.setData(makeGames(), [{ id: 'mix', label: 'Mix', gameIds: ['hk', 'nope', 'celeste'] }]);
    expect(actions.filteredGames().map((g) => g.id)).toEqual(['hk', 'celeste']);
    expect(categoryGames(state, 'mix').map((g) => g.id)).toEqual(['hk', 'celeste']);
    expect(categoryGames(state, 'missing')).toEqual([]);
  });

  it('a game can be listed in several categories', () => {
    const [, actions] = mountStore();
    actions.setData(makeGames(), [
      { id: 'all', label: 'All', gameIds: ['celeste', 'hk'] },
      { id: 'rpg', label: 'RPG', gameIds: ['hk'] },
    ]);
    expect(actions.filteredGames().map((g) => g.id)).toEqual(['celeste', 'hk']);
    actions.navigateCategory('next');
    expect(actions.filteredGames().map((g) => g.id)).toEqual(['hk']);
  });

  it('selectGameById stays on the current tab when the game is listed there', () => {
    const [state, actions] = mountStore();
    actions.setData(makeGames(), [
      { id: 'rpg', label: 'RPG', gameIds: ['hk'] },
      { id: 'all', label: 'All', gameIds: ['celeste', 'hk'] },
    ]);
    actions.setSelectedCategory('all');
    actions.selectGameById('hk');
    expect(state.selectedCategoryId).toBe('all');
    expect(state.selectedGameIndex).toBe(1);
  });

  it('selectGameById ignores a game that is in no category', () => {
    const [state, actions] = mountStore();
    actions.setData(makeGames(), [{ id: 'rpg', label: 'RPG', gameIds: ['hk'] }]);
    actions.selectGameById('celeste');
    expect(state.selectedCategoryId).toBe('rpg');
    expect(state.selectedGameIndex).toBe(0);
  });

  it('synthesises an "All games" tab sorted by title when no categories are configured', () => {
    setLocale('en');
    const [state, actions] = mountStore();
    actions.setData(makeGames(), []);
    expect(state.categories).toEqual([
      { id: ALL_GAMES_CATEGORY_ID, label: 'All games', gameIds: ['celeste', 'hk'] },
    ]);
    expect(state.selectedCategoryId).toBe(ALL_GAMES_CATEGORY_ID);
  });

  it('does not synthesise a tab when there are no games either', () => {
    const [state, actions] = mountStore();
    actions.setData([], []);
    expect(state.categories).toEqual([]);
  });

  it('slideshowGames leaves out games that are in no category', () => {
    const [state, actions] = mountStore();
    actions.setData(makeGames(), [{ id: 'rpg', label: 'RPG', gameIds: ['hk'] }]);
    expect(slideshowGames(state).map((g) => g.id)).toEqual(['hk']);
  });
});

describe('LauncherStore launch picker', () => {
  const multi = (): Game =>
    makeGame({
      id: 'multi',
      launchOptions: [launchOption({ label: 'A' }), launchOption({ label: 'B' }), launchOption()],
    });

  function mountWithMulti() {
    const store = mountStore();
    store[1].setData(
      [multi(), makeGame({ id: 'single' })],
      [{ id: 'c', label: 'C', gameIds: ['multi', 'single'] }],
    );
    return store;
  }

  it('opens on a multi-option game and wraps left/right', () => {
    const [state, actions] = mountWithMulti();
    actions.openLaunchPicker();
    expect(state.launchPickerOpen).toBe(true);
    expect(state.selectedLaunchOptionIndex).toBe(0);
    actions.navigateLaunchOption('left');
    expect(state.selectedLaunchOptionIndex).toBe(2);
    actions.navigateLaunchOption('right');
    expect(state.selectedLaunchOptionIndex).toBe(0);
    actions.closeLaunchPicker();
    expect(state.launchPickerOpen).toBe(false);
  });

  it('never opens for a single-option game', () => {
    const [state, actions] = mountWithMulti();
    actions.navigateCarousel('right');
    actions.openLaunchPicker();
    expect(state.launchPickerOpen).toBe(false);
  });

  it('ignores navigation while closed', () => {
    const [state, actions] = mountWithMulti();
    actions.navigateLaunchOption('right');
    expect(state.selectedLaunchOptionIndex).toBe(0);
  });

  it('closes whenever the selected game changes', () => {
    const [state, actions] = mountWithMulti();
    actions.openLaunchPicker();
    actions.navigateLaunchOption('right');
    actions.navigateCarousel('right');
    expect(state.launchPickerOpen).toBe(false);
    expect(state.selectedLaunchOptionIndex).toBe(0);

    actions.selectGameById('multi');
    actions.openLaunchPicker();
    actions.setOnlyGameId('single');
    expect(state.launchPickerOpen).toBe(false);
  });

  it('setLaunchingGame records the option and clears it with the game', () => {
    const [state, actions] = mountWithMulti();
    actions.setLaunchingGame(multi(), 2, 3);
    expect(state.launchingOptionIndex).toBe(2);
    expect(state.launchingSlot).toBe(3);
    actions.setLaunchingGame(null);
    expect(state.launchingGame).toBeNull();
    expect(state.launchingOptionIndex).toBe(0);
    expect(state.launchingSlot).toBeNull();
  });

  const personal = (): Game =>
    makeGame({
      id: 'ico',
      launchOptions: [
        launchOption({ label: 'Play', type: 'pcsx2', isoPath: '/g/ico.iso' }),
        launchOption({ label: 'Unlocked', type: 'pcsx2', isoPath: '/g/ico.iso' }),
        launchOption({ type: 'pcsx2', isoPath: '/g/ico.iso', personalSave: true }),
      ],
    });
  const ada = { id: 'u1', name: 'Ada', image: null };

  it('walks the slot tiles of a personal-save option and keeps its focus across sign-in / out', () => {
    const [state, actions] = mountStore();
    actions.setData([personal()], [{ id: 'c', label: 'C', gameIds: ['ico'] }]);
    actions.setPlayer({ enabled: true, personalSaves: true });
    actions.openLaunchPicker();
    // A guest doesn't see personal-save at all.
    expect(actions.currentLaunchTiles().map((t) => t.optionIndex)).toEqual([0, 1]);
    actions.navigateLaunchOption('right');

    actions.setPlayer({ info: ada });
    expect(state.launchPickerOpen).toBe(true);
    expect(actions.currentLaunchTiles()).toHaveLength(5);
    expect(actions.currentLaunchTiles()[state.selectedLaunchOptionIndex].optionIndex).toBe(1);
    actions.closeLaunchPicker();
    actions.openLaunchPicker();
    // The player's slots come first.
    expect(actions.currentLaunchTiles()[state.selectedLaunchOptionIndex].slot).toBe(1);
    actions.navigateLaunchOption('right');
    actions.navigateLaunchOption('right');
    expect(actions.currentLaunchTiles()[state.selectedLaunchOptionIndex].slot).toBe(3);
    actions.navigateLaunchOption('right');
    expect(actions.currentLaunchTiles()[state.selectedLaunchOptionIndex].optionIndex).toBe(0);
    actions.navigateLaunchOption('left');

    actions.setPlayer({ info: null });
    expect(actions.currentLaunchTiles()).toHaveLength(2);
    expect(state.selectedLaunchOptionIndex).toBe(0);
  });
});

describe('LauncherStore ui config', () => {
  it('setUiConfig applies the configured language', () => {
    const [, actions] = mountStore();
    actions.setUiConfig({ ...DEFAULT_UI_CONFIG, language: 'fr' });
    expect(locale()).toBe('fr');
    actions.setUiConfig({ ...DEFAULT_UI_CONFIG, language: 'klingon' });
    expect(locale()).toBe('en');
  });
});

describe('LauncherStore reducers', () => {
  it('askSignInToLaunch opens the account panel, and leaving it forgets the launch', () => {
    const [state, actions] = mountStore();
    const launch = { gameId: 'celeste', optionIndex: 1, slot: null, guest: true };
    actions.askSignInToLaunch(launch);
    expect(state.view).toBe('account');
    expect(state.signInToLaunch).toEqual(launch);
    actions.setView('main');
    expect(state.signInToLaunch).toBeNull();
  });

  it('setData keeps the configured category order and snaps selection to the first', () => {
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
          country: ['CA'],
          releaseDate: '2024',
          screenshotUrls: [],
          launchOptions: [
            {
              label: null,
              description: null,
              imageUrl: null,
              personalSave: false,
              type: 'steam',
              appId: 600000,
            },
          ],
          controllerLayout: {},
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

describe('shownOptions', () => {
  const categories: Category[] = [
    { id: FAVORITES_CATEGORY_ID, label: 'Favourites', gameIds: ['thps4'] },
    { id: 'ps2', label: 'PS2', gameIds: ['thps4', 'ico'], shownOptions: { thps4: [0] } },
    { id: 'challenges', label: 'Challenges', gameIds: ['thps4'], shownOptions: { thps4: [2, 1] } },
    { id: 'all', label: 'All', gameIds: ['ico'] },
  ];

  it("is the selected category's list, or everything without one", () => {
    expect(shownOptions(categories, 'challenges', 'thps4')).toEqual([2, 1]);
    expect(shownOptions(categories, 'ps2', 'thps4')).toEqual([0]);
    expect(shownOptions(categories, 'ps2', 'ico')).toBeUndefined();
  });

  it('is what the categories offer between them in the Favourites tab', () => {
    expect(shownOptions(categories, FAVORITES_CATEGORY_ID, 'thps4')).toEqual([0, 1, 2]);
    expect(shownOptions(categories, FAVORITES_CATEGORY_ID, 'ico')).toBeUndefined();
    expect(shownOptions(categories, null, 'unlisted')).toBeUndefined();
  });
});

describe('Favourites category', () => {
  const ada = { id: 'u1', name: 'Ada', image: null };

  it('withFavorites puts the installed, listed favourites first in the player order', () => {
    const base = makeCategories();
    expect(withFavorites(base, null, 'Favourites')).toBe(base);
    expect(withFavorites(base, [], 'Favourites')).toBe(base);
    expect(withFavorites(base, ['unknown'], 'Favourites')).toBe(base);
    expect(withFavorites(base, ['hk', 'unknown', 'celeste', 'hk'], 'Favourites')[0]).toEqual({
      id: FAVORITES_CATEGORY_ID,
      label: 'Favourites',
      gameIds: ['hk', 'celeste'],
    });
  });

  it('appears first when a player with favourites signs in and goes on sign-out', () => {
    setLocale('en');
    const [state, actions] = mountStore();
    actions.setData(makeGames(), makeCategories());
    actions.setPlayer({ favorites: ['hk'] });
    expect(state.categories.map((c) => c.id)).toEqual(['arcade', 'rpg']);

    actions.setPlayer({ info: ada, favorites: ['hk'] });
    expect(state.categories.map((c) => c.id)).toEqual([FAVORITES_CATEGORY_ID, 'arcade', 'rpg']);
    expect(state.categories[0].label).toBe('Favourites');
    expect(state.selectedCategoryId).toBe('arcade');

    actions.setSelectedCategory(FAVORITES_CATEGORY_ID);
    expect(actions.filteredGames().map((g) => g.id)).toEqual(['hk']);

    actions.setPlayer({ info: null, favorites: [] });
    expect(state.categories.map((c) => c.id)).toEqual(['arcade', 'rpg']);
    expect(state.selectedCategoryId).toBe('arcade');
  });

  it('follows favourite changes and keeps the selection inside the list', () => {
    const [state, actions] = mountStore();
    actions.setData(makeGames(), [{ id: 'all', label: 'All', gameIds: ['celeste', 'hk'] }]);
    actions.setPlayer({ info: ada, favorites: ['celeste', 'hk'] });
    actions.setSelectedCategory(FAVORITES_CATEGORY_ID);
    actions.navigateCarousel('right');
    expect(actions.currentGame()?.id).toBe('hk');

    actions.setPlayer({ favorites: ['celeste'] });
    expect(state.selectedCategoryId).toBe(FAVORITES_CATEGORY_ID);
    expect(actions.currentGame()?.id).toBe('celeste');

    actions.setPlayer({ favorites: [] });
    expect(state.categories.map((c) => c.id)).toEqual(['all']);
    expect(state.selectedCategoryId).toBe('all');
  });

  it('keeps the selected game and its open launch picker when the order changes', () => {
    const [state, actions] = mountStore();
    const launchOptions = [launchOption(), launchOption()];
    actions.setData(
      ['a', 'b', 'c'].map((id) => makeGame({ id, launchOptions })),
      [],
    );
    actions.setPlayer({ info: ada, favorites: ['c', 'b'] });
    actions.setSelectedCategory(FAVORITES_CATEGORY_ID);
    actions.openLaunchPicker();
    actions.navigateLaunchOption('right');

    actions.setPlayer({ favorites: ['a', 'b', 'c'] });
    expect(actions.currentGame()?.id).toBe('c');
    expect(state.launchPickerOpen).toBe(true);
    expect(state.selectedLaunchOptionIndex).toBe(1);

    // No favourite any more: the open picker was about that game.
    actions.setPlayer({ favorites: ['a', 'b'] });
    expect(actions.currentGame()?.id).toBe('b');
    expect(state.launchPickerOpen).toBe(false);
  });

  it('survives a library reload', () => {
    const [state, actions] = mountStore();
    actions.setPlayer({ info: ada, favorites: ['hk'] });
    actions.setData(makeGames(), makeCategories());
    expect(state.categories[0].id).toBe(FAVORITES_CATEGORY_ID);
  });
});

describe('Preview category', () => {
  const admin = { id: 'u1', name: 'Admin', image: null };
  const withPreview = (): Game[] => [
    ...makeGames(),
    { ...makeGames()[0], id: 'celeste.preview', title: 'Celeste (draft)', preview: true },
  ];

  it('withPreviews lists only the preview packages the player may see', () => {
    const base = makeCategories();
    expect(withPreviews(base, withPreview(), [], 'Preview')).toBe(base);
    // A regular game named by the platform is no preview.
    expect(withPreviews(base, withPreview(), ['hk'], 'Preview')).toBe(base);
    expect(withPreviews(base, withPreview(), ['celeste.preview'], 'Preview')[0]).toEqual({
      id: PREVIEW_CATEGORY_ID,
      label: 'Preview',
      gameIds: ['celeste.preview'],
    });
  });

  it('is hidden from guests and from the implicit All games tab', () => {
    const [state, actions] = mountStore();
    actions.setData(withPreview(), []);
    expect(state.categories).toHaveLength(1);
    expect(state.categories[0].id).toBe(ALL_GAMES_CATEGORY_ID);
    expect(state.categories[0].gameIds).not.toContain('celeste.preview');

    // Even a category naming it doesn't show it.
    actions.setData(withPreview(), [{ id: 'x', label: 'X', gameIds: ['hk', 'celeste.preview'] }]);
    expect(state.categories[0].gameIds).toEqual(['hk']);
    // Nor previews the platform names before anyone signed in.
    actions.setPlayer({ previews: ['celeste.preview'] });
    expect(state.categories.map((c) => c.id)).toEqual(['x']);
  });

  it('appears first for a player the platform names and goes on sign-out', () => {
    setLocale('en');
    const [state, actions] = mountStore();
    actions.setData(withPreview(), makeCategories());
    actions.setPlayer({ info: admin, favorites: ['hk'], previews: ['celeste.preview'] });
    expect(state.categories.map((c) => c.id)).toEqual([
      PREVIEW_CATEGORY_ID,
      FAVORITES_CATEGORY_ID,
      'arcade',
      'rpg',
    ]);
    expect(state.categories[0].label).toBe('Preview');
    actions.setSelectedCategory(PREVIEW_CATEGORY_ID);
    expect(actions.currentGame()?.id).toBe('celeste.preview');

    actions.setPlayer({ info: null, favorites: [], previews: [] });
    expect(state.categories.map((c) => c.id)).toEqual(['arcade', 'rpg']);
    expect(state.selectedCategoryId).toBe('arcade');
  });
});

describe('LauncherStore reloadData', () => {
  const ids = (games: Game[]) => games.map((g) => g.id);

  it('keeps the selected tab and game when packages come and go', () => {
    const [state, actions] = mountStore();
    actions.setData(
      [makeGame({ id: 'a' }), makeGame({ id: 'b' }), makeGame({ id: 'c' })],
      [
        { id: 'one', label: 'One', gameIds: ['a'] },
        { id: 'two', label: 'Two', gameIds: ['b', 'c'] },
      ],
    );
    actions.setSelectedCategory('two');
    actions.setSelectedGameIndex(1);
    expect(actions.currentGame()?.id).toBe('c');

    actions.reloadData(
      [makeGame({ id: 'a' }), makeGame({ id: 'b' }), makeGame({ id: 'c' }), makeGame({ id: 'n' })],
      [
        { id: 'one', label: 'One', gameIds: ['a'] },
        { id: 'two', label: 'Two', gameIds: ['n', 'b', 'c'] },
      ],
    );
    expect(state.selectedCategoryId).toBe('two');
    expect(ids(actions.filteredGames())).toEqual(['n', 'b', 'c']);
    expect(actions.currentGame()?.id).toBe('c');
  });

  it('falls back to the tab start when the selected game or tab is gone', () => {
    const [state, actions] = mountStore();
    actions.setData(
      [makeGame({ id: 'a' }), makeGame({ id: 'b' })],
      [
        { id: 'one', label: 'One', gameIds: ['a'] },
        { id: 'two', label: 'Two', gameIds: ['b'] },
      ],
    );
    actions.setSelectedCategory('two');
    actions.reloadData([makeGame({ id: 'a' })], [{ id: 'one', label: 'One', gameIds: ['a'] }]);
    expect(state.selectedCategoryId).toBe('one');
    expect(actions.currentGame()?.id).toBe('a');
  });

  it('shows the first package of a launcher that started with none', () => {
    const [state, actions] = mountStore();
    actions.setData([], []);
    expect(state.selectedCategoryId).toBe('');
    actions.reloadData([makeGame({ id: 'a' })], []);
    expect(state.selectedCategoryId).toBe(ALL_GAMES_CATEGORY_ID);
    expect(actions.currentGame()?.id).toBe('a');
  });

  it('keeps the launch picker open on an unchanged game only', () => {
    const [state, actions] = mountStore();
    const two = [launchOption(), launchOption()];
    actions.setData([makeGame({ id: 'a', launchOptions: two })], []);
    actions.openLaunchPicker();
    actions.navigateLaunchOption('right');

    actions.reloadData(
      [makeGame({ id: 'a', title: 'A, renamed', launchOptions: two }), makeGame({ id: 'b' })],
      [],
    );
    expect(state.launchPickerOpen).toBe(true);
    expect(state.selectedLaunchOptionIndex).toBe(1);

    actions.reloadData([makeGame({ id: 'a', launchOptions: [...two, launchOption()] })], []);
    expect(state.launchPickerOpen).toBe(false);
  });

  it('forgets a launch waiting for a sign-in when its option may be another one now', () => {
    const [state, actions] = mountStore();
    const two = [launchOption(), launchOption()];
    const launch = { gameId: 'a', optionIndex: 1, slot: null, guest: true };
    actions.setData([makeGame({ id: 'a', launchOptions: two })], []);
    actions.askSignInToLaunch(launch);

    actions.reloadData([makeGame({ id: 'a', launchOptions: [...two] }), makeGame({ id: 'b' })], []);
    expect(state.signInToLaunch).toEqual(launch);

    actions.reloadData([makeGame({ id: 'a', launchOptions: [launchOption(), ...two] })], []);
    expect(state.signInToLaunch).toBeNull();
    // The sign-in goes on.
    expect(state.view).toBe('account');
  });

  it('shows the other games while the only game allowed is gone', () => {
    const [state, actions] = mountStore();
    const [a, b, c] = ['a', 'b', 'c'].map((id) => makeGame({ id }));
    actions.setData([a, b, c], []);
    actions.setOnlyGameId('b');
    expect(ids(actions.filteredGames())).toEqual(['b']);

    actions.reloadData([a, c], []);
    expect(ids(actions.filteredGames())).toEqual(['a', 'c']);
    expect(ids(slideshowGames(state))).toEqual(['a', 'c']);
    expect(canShowSlideshow(state)).toBe(true);
    actions.navigateCarousel('right');
    expect(actions.currentGame()?.id).toBe('c');
    actions.selectGameById('a');
    expect(actions.currentGame()?.id).toBe('a');
    actions.navigateCarousel('right');

    // Back again, and with it the restriction.
    actions.reloadData([a, b, c], []);
    expect(ids(actions.filteredGames())).toEqual(['b']);
    expect(actions.currentGame()?.id).toBe('b');
  });

  it('drops a locked category the reload removed', () => {
    const [state, actions] = mountStore();
    actions.setData([makeGame({ id: 'a' })], [{ id: 'one', label: 'One', gameIds: ['a'] }]);
    actions.setLockedCategoryId('one');
    actions.reloadData([makeGame({ id: 'a' })], [{ id: 'other', label: 'Other', gameIds: ['a'] }]);
    expect(state.lockedCategoryId).toBeNull();
    expect(state.selectedCategoryId).toBe('other');
  });
});
