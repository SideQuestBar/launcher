// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-08 - `dispatchAction` gating order. Drives the full input matrix
// (INPUT-70..INPUT-77) with stub callbacks.
//
// The dispatcher receives every keyboard and controller event in the
// launcher and routes to one of: in-game idle prompt → easter-egg →
// close-confirm → playing menu → konami → pre-launch countdown → main
// switch. Each gate short-circuits the next, and the test matrix here pins
// that ordering down so refactors can't accidentally re-order the checks.
//
// The idle-slideshow dismissal and its post-dismiss cooldown are gates
// BEFORE the dispatcher, owned by App.tsx's two input handlers - their
// coverage (INPUT-70) lives in `App.test.tsx`, against the code that
// actually runs.

import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { type LauncherActions, type LauncherState, PREVIEW_CATEGORY_ID } from '../store';
import {
  DEFAULT_PLAYER_STATE,
  DEFAULT_UI_CONFIG,
  type Game,
  type LaunchOption,
  type PlayingPhase,
  type PlayingSubView,
  type UiConfig,
} from '../types';
import {
  type DispatchContext,
  dispatchAction,
  startSignInLaunch,
  switchCategory,
} from './dispatchAction';
import { subscribe } from './eventBus';
import { signInFunnel } from './signInFunnel';
import { configureUsage, flushUsage } from './usage';

const makeUiConfig = (): UiConfig => ({ ...DEFAULT_UI_CONFIG });

const makeGame = (id = 'celeste'): Game => ({
  id,
  title: id,
  developer: 'Test',
  players: '1',
  country: ['US'],
  releaseDate: '2024',
  screenshotUrls: [],
  launchOptions: [
    {
      label: null,
      description: null,
      imageUrl: null,
      personalSave: false,
      type: 'executable',
      path: '/bin/true',
      args: [],
    },
  ],
  controllerLayout: {},
  description: ['a'],
});

const makeState = (overrides: Partial<LauncherState> = {}): LauncherState => ({
  view: 'main',
  games: [makeGame()],
  categories: [{ id: 'arcade', label: 'Arcade', gameIds: ['celeste'] }],
  selectedCategoryId: 'arcade',
  selectedGameIndex: 0,
  selectedScreenshotIndex: 0,
  controllerCount: 1,
  gameRunning: false,
  runningGameId: null,
  locked: false,
  onlyGameId: null,
  lockedCategoryId: null,
  uiConfig: makeUiConfig(),
  launchPickerOpen: false,
  selectedLaunchOptionIndex: 0,
  launchingGame: null,
  launchingOptionIndex: 0,
  launchingSlot: null,
  launching: false,
  ingameMenuActive: false,
  playtimes: {},
  idleActive: false,
  player: DEFAULT_PLAYER_STATE,
  signInToLaunch: null,
  ...overrides,
});

const makeActions = (): LauncherActions => ({
  setView: vi.fn(),
  askSignInToLaunch: vi.fn(),
  setData: vi.fn(),
  reloadData: vi.fn(),
  setUiConfig: vi.fn(),
  setSelectedCategory: vi.fn(),
  setSelectedGameIndex: vi.fn(),
  selectGameById: vi.fn(),
  navigateCarousel: vi.fn(),
  navigateCategory: vi.fn(),
  navigateScreenshot: vi.fn(),
  setControllerCount: vi.fn(),
  adjustControllerCount: vi.fn(),
  setGameRunning: vi.fn(),
  setLocked: vi.fn(),
  setOnlyGameId: vi.fn(),
  setLockedCategoryId: vi.fn(),
  openLaunchPicker: vi.fn(),
  closeLaunchPicker: vi.fn(),
  navigateLaunchOption: vi.fn(),
  setLaunchingGame: vi.fn(),
  setLaunching: vi.fn(),
  setIngameMenuActive: vi.fn(),
  setPlaytimes: vi.fn(),
  setIdleActive: vi.fn(),
  setPlayer: vi.fn(),
  filteredGames: vi.fn(() => []),
  currentGame: vi.fn(() => undefined),
  currentLaunchTiles: vi.fn(() => []),
  currentShownOptions: vi.fn(() => undefined),
});

interface CtxBag {
  ctx: DispatchContext;
  state: LauncherState;
  actions: LauncherActions;
  closeConfirmActive: ReturnType<typeof vi.fn>;
  inGameIdlePromptActive: ReturnType<typeof vi.fn>;
  idleCountdownActive: ReturnType<typeof vi.fn>;
  playingSubView: ReturnType<typeof vi.fn>;
  playingMenuIndex: ReturnType<typeof vi.fn>;
  closeConfirmFocusIndex: ReturnType<typeof vi.fn>;
  inGameIdleFocusIndex: ReturnType<typeof vi.fn>;
  playingPhase: ReturnType<typeof vi.fn>;
  currentGame: ReturnType<typeof vi.fn>;
  playingMenuItems: ReturnType<typeof vi.fn>;
  panelAtBottom: ReturnType<typeof vi.fn>;
  startLaunchOrCountdown: ReturnType<typeof vi.fn>;
  cancelPreLaunch: ReturnType<typeof vi.fn>;
  doCloseGame: ReturnType<typeof vi.fn>;
  confirmClose: ReturnType<typeof vi.fn>;
  resolveIngameIdlePrompt: ReturnType<typeof vi.fn>;
  returnToGame: ReturnType<typeof vi.fn>;
  handlePlayingMenuItem: ReturnType<typeof vi.fn>;
  advanceKonami: ReturnType<typeof vi.fn>;
  easterEggFound: ReturnType<typeof vi.fn>;
  openSettingsAt: ReturnType<typeof vi.fn>;
  toggleFavorite: ReturnType<typeof vi.fn>;
  signOutPlayer: ReturnType<typeof vi.fn>;
  setCloseConfirmActive: ReturnType<typeof vi.fn>;
  setCloseConfirmFocusIndex: ReturnType<typeof vi.fn>;
  setInGameIdlePromptActive: ReturnType<typeof vi.fn>;
  setInGameIdleFocusIndex: ReturnType<typeof vi.fn>;
  setIdleCountdownActive: ReturnType<typeof vi.fn>;
  setPlayingMenuIndex: ReturnType<typeof vi.fn>;
  setPlayingSubView: ReturnType<typeof vi.fn>;
}

function makeCtx(
  overrides: {
    state?: Partial<LauncherState>;
    closeConfirmActive?: boolean;
    closeConfirmFocusIndex?: number;
    inGameIdlePromptActive?: boolean;
    inGameIdleFocusIndex?: number;
    idleCountdownActive?: boolean;
    playingMenuIndex?: number;
    playingSubView?: PlayingSubView;
    playingPhase?: PlayingPhase;
    currentGame?: Game | undefined;
    playingMenuItems?: { id: string }[];
    advanceKonamiReturnValue?: boolean;
    panelAtBottom?: boolean;
  } = {},
): CtxBag {
  const state = makeState(overrides.state);
  const actions = makeActions();
  const bag = {
    closeConfirmActive: vi.fn(() => overrides.closeConfirmActive ?? false),
    inGameIdlePromptActive: vi.fn(() => overrides.inGameIdlePromptActive ?? false),
    idleCountdownActive: vi.fn(() => overrides.idleCountdownActive ?? false),
    playingSubView: vi.fn(() => overrides.playingSubView ?? null),
    playingMenuIndex: vi.fn(() => overrides.playingMenuIndex ?? 0),
    closeConfirmFocusIndex: vi.fn(() => overrides.closeConfirmFocusIndex ?? 0),
    inGameIdleFocusIndex: vi.fn(() => overrides.inGameIdleFocusIndex ?? 1),
    playingPhase: vi.fn(() => overrides.playingPhase ?? ('playing' as PlayingPhase)),
    currentGame: vi.fn(() => overrides.currentGame ?? makeGame()),
    playingMenuItems: vi.fn(() => overrides.playingMenuItems ?? [{ id: 'resume' }]),
    panelAtBottom: vi.fn(() => overrides.panelAtBottom ?? true),
    startLaunchOrCountdown: vi.fn(),
    cancelPreLaunch: vi.fn(),
    doCloseGame: vi.fn(),
    confirmClose: vi.fn(),
    resolveIngameIdlePrompt: vi.fn(),
    returnToGame: vi.fn(),
    handlePlayingMenuItem: vi.fn(),
    advanceKonami: vi.fn(() => overrides.advanceKonamiReturnValue ?? false),
    easterEggFound: vi.fn(),
    openSettingsAt: vi.fn(),
    toggleFavorite: vi.fn(),
    signOutPlayer: vi.fn(),
    setCloseConfirmActive: vi.fn(),
    setCloseConfirmFocusIndex: vi.fn(),
    setInGameIdlePromptActive: vi.fn(),
    setInGameIdleFocusIndex: vi.fn(),
    setIdleCountdownActive: vi.fn(),
    setPlayingMenuIndex: vi.fn(),
    setPlayingSubView: vi.fn(),
  };
  const ctx: DispatchContext = {
    state,
    actions,
    closeConfirmActive: bag.closeConfirmActive,
    closeConfirmFocusIndex: bag.closeConfirmFocusIndex,
    inGameIdlePromptActive: bag.inGameIdlePromptActive,
    inGameIdleFocusIndex: bag.inGameIdleFocusIndex,
    idleCountdownActive: bag.idleCountdownActive,
    playingMenuIndex: bag.playingMenuIndex,
    playingSubView: bag.playingSubView,
    playingPhase: bag.playingPhase,
    currentGame: bag.currentGame,
    playingMenuItems: bag.playingMenuItems as unknown as DispatchContext['playingMenuItems'],
    panelAtBottom: bag.panelAtBottom,
    setCloseConfirmActive: bag.setCloseConfirmActive,
    setCloseConfirmFocusIndex: bag.setCloseConfirmFocusIndex,
    setInGameIdlePromptActive: bag.setInGameIdlePromptActive,
    setInGameIdleFocusIndex: bag.setInGameIdleFocusIndex,
    setIdleCountdownActive: bag.setIdleCountdownActive,
    setPlayingMenuIndex: bag.setPlayingMenuIndex,
    setPlayingSubView: bag.setPlayingSubView,
    startLaunchOrCountdown: bag.startLaunchOrCountdown,
    cancelPreLaunch: bag.cancelPreLaunch,
    doCloseGame: bag.doCloseGame,
    confirmClose: bag.confirmClose,
    resolveIngameIdlePrompt: bag.resolveIngameIdlePrompt,
    returnToGame: bag.returnToGame,
    handlePlayingMenuItem: bag.handlePlayingMenuItem,
    advanceKonami: bag.advanceKonami,
    easterEggFound: bag.easterEggFound,
    openSettingsAt: bag.openSettingsAt,
    toggleFavorite: bag.toggleFavorite,
    signOutPlayer: bag.signOutPlayer,
  };
  return { ctx, state, actions, ...bag };
}

// ── INPUT-71 easter egg gate ────────────────────────────────────────────────

describe('easter-egg view (INPUT-71)', () => {
  it('B exits back to main; any other input is consumed', () => {
    const { ctx, actions } = makeCtx({ state: { view: 'easter-egg' } });
    dispatchAction('nav_left', 'pad', ctx);
    expect(actions.navigateCarousel).not.toHaveBeenCalled();
    expect(actions.setView).not.toHaveBeenCalled();
    dispatchAction('b', 'pad', ctx);
    expect(actions.setView).toHaveBeenCalledWith('main');
  });
});

// ── INPUT-72 close-confirm gate ─────────────────────────────────────────────

describe('close-game confirmation dialog (INPUT-72)', () => {
  it('A on focus=0 (Close / Restart game) confirms', () => {
    const { ctx, setCloseConfirmActive, confirmClose } = makeCtx({
      closeConfirmActive: true,
      closeConfirmFocusIndex: 0,
    });
    dispatchAction('a', 'pad', ctx);
    expect(setCloseConfirmActive).toHaveBeenCalledWith(false);
    expect(confirmClose).toHaveBeenCalledTimes(1);
  });

  it('A on focus=1 (Cancel) closes dialog without closing game', () => {
    const { ctx, setCloseConfirmActive, confirmClose } = makeCtx({
      closeConfirmActive: true,
      closeConfirmFocusIndex: 1,
    });
    dispatchAction('a', 'pad', ctx);
    expect(setCloseConfirmActive).toHaveBeenCalledWith(false);
    expect(confirmClose).not.toHaveBeenCalled();
  });

  it('home is treated as cancel (INPUT-72: home === b in this state)', () => {
    const { ctx, setCloseConfirmActive, confirmClose } = makeCtx({
      closeConfirmActive: true,
    });
    dispatchAction('home', 'pad', ctx);
    expect(setCloseConfirmActive).toHaveBeenCalledWith(false);
    expect(confirmClose).not.toHaveBeenCalled();
  });

  it('nav_left/right cycles focus modulo 2', () => {
    const { ctx, setCloseConfirmFocusIndex } = makeCtx({
      closeConfirmActive: true,
      closeConfirmFocusIndex: 0,
    });
    dispatchAction('nav_right', 'pad', ctx);
    expect(setCloseConfirmFocusIndex).toHaveBeenCalledWith(1);
  });
});

// ── INPUT-73 in-game menu gate ──────────────────────────────────────────────

describe('in-game menu routing (INPUT-73)', () => {
  function inGameMenuCtx(extra: { playingSubView?: 'help' | 'about-game' } = {}) {
    return makeCtx({
      state: {
        gameRunning: true,
        view: 'playing',
        ingameMenuActive: true,
      },
      playingMenuItems: [
        { id: 'resume' },
        { id: 'settings' },
        { id: 'help' },
        { id: 'about' },
        { id: 'exit' },
      ],
      playingMenuIndex: 0,
      playingSubView: extra.playingSubView ?? null,
    });
  }

  it('A activates the focused menu item', () => {
    const { ctx, handlePlayingMenuItem } = inGameMenuCtx();
    dispatchAction('a', 'pad', ctx);
    expect(handlePlayingMenuItem).toHaveBeenCalledWith('resume');
  });

  it('B closes the menu and returns the user to the game', () => {
    const { ctx, actions, setPlayingSubView, returnToGame } = inGameMenuCtx();
    dispatchAction('b', 'pad', ctx);
    expect(actions.setIngameMenuActive).toHaveBeenCalledWith(false);
    expect(setPlayingSubView).toHaveBeenCalledWith(null);
    expect(returnToGame).toHaveBeenCalledTimes(1);
  });

  it('home is treated as "return to game" - does not bounce back into Settings', () => {
    const { ctx, returnToGame, actions } = inGameMenuCtx();
    dispatchAction('home', 'pad', ctx);
    expect(actions.setIngameMenuActive).toHaveBeenCalledWith(false);
    expect(returnToGame).toHaveBeenCalledTimes(1);
    // Critical regression guard: the home branch at the bottom of the
    // dispatcher must not fire while the in-game menu is active, otherwise
    // pressing Guide here would re-open the Settings view behind the menu.
    expect(actions.setView).not.toHaveBeenCalled();
  });

  it('nav_up/nav_down cycles the menu selection modulo item count', () => {
    const { ctx, setPlayingMenuIndex } = inGameMenuCtx();
    dispatchAction('nav_down', 'pad', ctx);
    // 5 items, current index 0, next is 1.
    expect(setPlayingMenuIndex).toHaveBeenCalledWith(1);
    setPlayingMenuIndex.mockClear();
    dispatchAction('nav_up', 'pad', ctx);
    // wrap: (0 - 1 + 5) % 5 === 4
    expect(setPlayingMenuIndex).toHaveBeenCalledWith(4);
  });

  it('x/y are ignored while the in-game menu is open', () => {
    const { ctx, actions, handlePlayingMenuItem } = inGameMenuCtx();
    dispatchAction('x', 'pad', ctx);
    dispatchAction('y', 'pad', ctx);
    expect(handlePlayingMenuItem).not.toHaveBeenCalled();
    expect(actions.setView).not.toHaveBeenCalled();
  });

  it('sub-view: B returns to the menu root (clears subView)', () => {
    const { ctx, setPlayingSubView, returnToGame } = inGameMenuCtx({ playingSubView: 'help' });
    dispatchAction('b', 'pad', ctx);
    expect(setPlayingSubView).toHaveBeenCalledWith(null);
    // Must NOT return to the game from inside a sub-view - only from the
    // menu root.
    expect(returnToGame).not.toHaveBeenCalled();
  });
});

// ── INPUT-74 konami partial-match consumption ───────────────────────────────

describe('konami partial-match consumption (INPUT-74)', () => {
  it('controller action that advances konami is consumed when not final', () => {
    // advanceKonami returns false → still mid-sequence. Dispatcher should
    // still treat the action as konami-eligible and avoid downstream
    // routing.
    const { ctx, actions, advanceKonami, startLaunchOrCountdown } = makeCtx({
      advanceKonamiReturnValue: false,
    });
    dispatchAction('nav_up', 'pad', ctx);
    expect(advanceKonami).toHaveBeenCalledWith('nav_up');
    expect(actions.setView).not.toHaveBeenCalled();
    expect(startLaunchOrCountdown).not.toHaveBeenCalled();
  });

  it('keyboard nav advances konami but does not auto-launch on partial match', () => {
    const { ctx, actions, advanceKonami } = makeCtx({ advanceKonamiReturnValue: false });
    dispatchAction('nav_down', 'kb', ctx);
    expect(advanceKonami).toHaveBeenCalledWith('nav_down');
    expect(actions.setView).not.toHaveBeenCalled();
  });

  it('completing the sequence opens the easter egg', () => {
    const { ctx, easterEggFound } = makeCtx({ advanceKonamiReturnValue: true });
    dispatchAction('a', 'pad', ctx);
    expect(easterEggFound).toHaveBeenCalledTimes(1);
  });
});

// ── INPUT-75 pre-launch countdown gate ──────────────────────────────────────

describe('pre-launch countdown (INPUT-75)', () => {
  it('controller B cancels', () => {
    const { ctx, cancelPreLaunch } = makeCtx({
      state: { launchingGame: makeGame() },
    });
    dispatchAction('b', 'pad', ctx);
    expect(cancelPreLaunch).toHaveBeenCalledTimes(1);
  });

  it('keyboard Y (Escape) cancels', () => {
    const { ctx, cancelPreLaunch } = makeCtx({
      state: { launchingGame: makeGame() },
    });
    dispatchAction('y', 'kb', ctx);
    expect(cancelPreLaunch).toHaveBeenCalledTimes(1);
  });

  it('other actions are swallowed', () => {
    const { ctx, actions, startLaunchOrCountdown } = makeCtx({
      state: { launchingGame: makeGame() },
    });
    dispatchAction('a', 'pad', ctx);
    expect(actions.navigateCarousel).not.toHaveBeenCalled();
    expect(startLaunchOrCountdown).not.toHaveBeenCalled();
  });
});

// ── INPUT-76 main view dispatch ─────────────────────────────────────────────

describe('main view dispatch', () => {
  it('nav_left/right drives the carousel', () => {
    const { ctx, actions } = makeCtx();
    dispatchAction('nav_left', 'pad', ctx);
    dispatchAction('nav_right', 'pad', ctx);
    expect(actions.navigateCarousel).toHaveBeenNthCalledWith(1, 'left');
    expect(actions.navigateCarousel).toHaveBeenNthCalledWith(2, 'right');
  });

  it('lb/rb cycles categories', () => {
    const { ctx, actions } = makeCtx();
    dispatchAction('lb', 'pad', ctx);
    dispatchAction('rb', 'pad', ctx);
    expect(actions.navigateCategory).toHaveBeenNthCalledWith(1, 'prev');
    expect(actions.navigateCategory).toHaveBeenNthCalledWith(2, 'next');
  });

  it('A launches the currently-selected game', () => {
    const game = makeGame('hk');
    const { ctx, actions, startLaunchOrCountdown } = makeCtx({ currentGame: game });
    dispatchAction('a', 'pad', ctx);
    expect(startLaunchOrCountdown).toHaveBeenCalledWith(game, 0, null);
    expect(actions.openLaunchPicker).not.toHaveBeenCalled();
  });

  it('Y opens settings into the help subview', () => {
    const { ctx, actions, openSettingsAt } = makeCtx();
    dispatchAction('y', 'pad', ctx);
    expect(openSettingsAt).toHaveBeenCalledWith('help');
    expect(actions.setView).toHaveBeenCalledWith('settings');
  });

  it('home opens settings when no game running (INPUT-38)', () => {
    const { ctx, actions } = makeCtx();
    dispatchAction('home', 'pad', ctx);
    expect(actions.setView).toHaveBeenCalledWith('settings');
  });

  it('home opens the in-game menu when a game IS running (INPUT-39)', () => {
    const { ctx, actions, setPlayingMenuIndex } = makeCtx({
      state: {
        gameRunning: true,
        ingameMenuActive: false,
        view: 'playing',
      },
    });
    dispatchAction('home', 'pad', ctx);
    expect(actions.setIngameMenuActive).toHaveBeenCalledWith(true);
    expect(setPlayingMenuIndex).toHaveBeenCalledWith(0);
  });

  it('X opens MediaOverlay when current game has screenshots', () => {
    const game = makeGame();
    game.screenshotUrls = ['game-asset://games/x/s1.jpg'];
    const { ctx, actions } = makeCtx({ currentGame: game });
    dispatchAction('x', 'pad', ctx);
    expect(actions.setView).toHaveBeenCalledWith('media');
  });

  it('X with no screenshots does not switch view (MEDIA-12)', () => {
    const game = makeGame();
    game.screenshotUrls = [];
    const { ctx, actions } = makeCtx({ currentGame: game });
    dispatchAction('x', 'pad', ctx);
    expect(actions.setView).not.toHaveBeenCalled();
  });
});

// ── launch-options picker ───────────────────────────────────────────────────

const multiOptionGame = (): Game => ({
  ...makeGame('multi'),
  launchOptions: [
    {
      label: 'Story',
      description: null,
      imageUrl: null,
      personalSave: false,
      type: 'steam',
      appId: 1,
    },
    {
      label: 'Versus',
      description: null,
      imageUrl: null,
      personalSave: false,
      type: 'steam',
      appId: 2,
    },
  ],
});

describe('launch-options picker', () => {
  it('A launches the one option the category shows, without the picker', () => {
    const { ctx, actions, startLaunchOrCountdown } = makeCtx({ currentGame: multiOptionGame() });
    ctx.shownOptions = () => [1];
    dispatchAction('a', 'pad', ctx);
    expect(actions.openLaunchPicker).not.toHaveBeenCalled();
    expect(startLaunchOrCountdown).toHaveBeenCalledWith(ctx.currentGame(), 1, null);
    dispatchAction('nav_down', 'pad', ctx);
    expect(actions.openLaunchPicker).not.toHaveBeenCalled();
  });

  it('A opens the picker instead of launching a multi-option game', () => {
    const { ctx, actions, startLaunchOrCountdown } = makeCtx({ currentGame: multiOptionGame() });
    dispatchAction('a', 'pad', ctx);
    expect(actions.openLaunchPicker).toHaveBeenCalledTimes(1);
    expect(startLaunchOrCountdown).not.toHaveBeenCalled();
  });

  it('down opens the picker once the description is scrolled to the end', () => {
    const { ctx, actions } = makeCtx({ currentGame: multiOptionGame(), panelAtBottom: true });
    dispatchAction('nav_down', 'pad', ctx);
    expect(actions.openLaunchPicker).toHaveBeenCalledTimes(1);
  });

  it('down scrolls the description first while there is more to read', () => {
    const onPanel = vi.fn();
    window.addEventListener('panel_input', onPanel);
    const { ctx, actions } = makeCtx({ currentGame: multiOptionGame(), panelAtBottom: false });
    dispatchAction('nav_down', 'pad', ctx);
    window.removeEventListener('panel_input', onPanel);
    expect(actions.openLaunchPicker).not.toHaveBeenCalled();
    expect(onPanel).toHaveBeenCalledTimes(1);
  });

  it('down only scrolls for a single-option game', () => {
    const { ctx, actions } = makeCtx({ panelAtBottom: true });
    dispatchAction('nav_down', 'pad', ctx);
    expect(actions.openLaunchPicker).not.toHaveBeenCalled();
  });

  it('left/right move the focused option while open', () => {
    const { ctx, actions } = makeCtx({
      currentGame: multiOptionGame(),
      state: { launchPickerOpen: true },
    });
    dispatchAction('nav_left', 'pad', ctx);
    dispatchAction('nav_right', 'pad', ctx);
    expect(actions.navigateLaunchOption).toHaveBeenNthCalledWith(1, 'left');
    expect(actions.navigateLaunchOption).toHaveBeenNthCalledWith(2, 'right');
    expect(actions.navigateCarousel).not.toHaveBeenCalled();
  });

  it('A launches the focused option and closes the picker', () => {
    const game = multiOptionGame();
    const { ctx, actions, startLaunchOrCountdown } = makeCtx({
      currentGame: game,
      state: { launchPickerOpen: true, selectedLaunchOptionIndex: 1 },
    });
    dispatchAction('a', 'pad', ctx);
    expect(actions.closeLaunchPicker).toHaveBeenCalledTimes(1);
    expect(startLaunchOrCountdown).toHaveBeenCalledWith(game, 1, null);
  });

  const personalGame = (): Game => {
    const ps2 = {
      description: null,
      imageUrl: null,
      type: 'pcsx2',
      isoPath: '/g/ico.iso',
    } as const;
    return {
      ...makeGame('ico'),
      launchOptions: [
        { ...ps2, label: 'Play', personalSave: false },
        { ...ps2, label: 'My saves', personalSave: true },
      ],
    };
  };

  it("a guest doesn't get the personal-save tile: A starts the only other option", () => {
    const game = personalGame();
    const { ctx, actions, startLaunchOrCountdown } = makeCtx({
      currentGame: game,
      state: { player: { ...DEFAULT_PLAYER_STATE, enabled: true, personalSaves: true } },
    });
    dispatchAction('a', 'pad', ctx);
    expect(actions.openLaunchPicker).not.toHaveBeenCalled();
    expect(actions.setView).not.toHaveBeenCalled();
    expect(startLaunchOrCountdown).toHaveBeenCalledWith(game, 0, null);
  });

  it('A on a slot tile launches the personal-save option on that slot', () => {
    const game = personalGame();
    const { ctx, startLaunchOrCountdown } = makeCtx({
      currentGame: game,
      state: {
        launchPickerOpen: true,
        // My save 1, My save 2, My save 3, Play
        selectedLaunchOptionIndex: 1,
        player: {
          ...DEFAULT_PLAYER_STATE,
          enabled: true,
          personalSaves: true,
          info: { id: 'u1', name: 'Ada', image: null },
        },
      },
    });
    dispatchAction('a', 'pad', ctx);
    expect(startLaunchOrCountdown).toHaveBeenCalledWith(game, 1, 2);
  });

  it('A on a game whose only visible tile is not option 0 launches that tile', () => {
    const ps2 = {
      description: null,
      imageUrl: null,
      type: 'pcsx2',
      isoPath: '/g/ico.iso',
    } as const;
    const game: Game = {
      ...makeGame('ico'),
      launchOptions: [
        { ...ps2, label: 'My saves', personalSave: true },
        { ...ps2, label: 'Play', personalSave: false },
      ],
    };
    // Personal saves off on this station: option 0 has no tile.
    const { ctx, actions, startLaunchOrCountdown } = makeCtx({ currentGame: game });
    dispatchAction('a', 'pad', ctx);
    expect(actions.openLaunchPicker).not.toHaveBeenCalled();
    expect(startLaunchOrCountdown).toHaveBeenCalledWith(game, 1, null);
  });

  it('A on a personal-save-only game opens the sign-in panel for a guest', () => {
    const ps2 = {
      description: null,
      imageUrl: null,
      type: 'pcsx2',
      isoPath: '/g/ico.iso',
    } as const;
    const game: Game = {
      ...makeGame('ico'),
      launchOptions: [{ ...ps2, label: 'My saves', personalSave: true }],
    };
    const { ctx, actions, startLaunchOrCountdown } = makeCtx({
      currentGame: game,
      state: { player: { ...DEFAULT_PLAYER_STATE, enabled: true, personalSaves: true } },
    });
    dispatchAction('a', 'pad', ctx);
    expect(actions.setView).toHaveBeenCalledWith('account');
    expect(startLaunchOrCountdown).not.toHaveBeenCalled();
  });

  it.each(['b', 'nav_up'] as const)('%s closes the picker', (action) => {
    const { ctx, actions, startLaunchOrCountdown } = makeCtx({
      currentGame: multiOptionGame(),
      state: { launchPickerOpen: true },
    });
    dispatchAction(action, 'pad', ctx);
    expect(actions.closeLaunchPicker).toHaveBeenCalledTimes(1);
    expect(startLaunchOrCountdown).not.toHaveBeenCalled();
  });

  it.each(['lb', 'rb', 'x', 'y', 'home', 'nav_down'] as const)(
    '%s is swallowed while open',
    (action) => {
      const { ctx, actions, openSettingsAt } = makeCtx({
        currentGame: multiOptionGame(),
        state: { launchPickerOpen: true },
      });
      dispatchAction(action, 'pad', ctx);
      expect(actions.navigateCategory).not.toHaveBeenCalled();
      expect(actions.setView).not.toHaveBeenCalled();
      expect(openSettingsAt).not.toHaveBeenCalled();
      expect(actions.openLaunchPicker).not.toHaveBeenCalled();
    },
  );

  it('LB / RB switch the leaderboard period while open', () => {
    const { ctx } = makeCtx({
      currentGame: multiOptionGame(),
      state: { launchPickerOpen: true },
    });
    const seen: string[] = [];
    const unsubscribe = subscribe('leaderboard_input', (a) => seen.push(a));
    dispatchAction('lb', 'pad', ctx);
    dispatchAction('rb', 'pad', ctx);
    unsubscribe();
    expect(seen).toEqual(['prev', 'next']);
  });

  it('a right stick press shows the next leaderboard period, picker open or not', () => {
    const seen: string[] = [];
    const unsubscribe = subscribe('leaderboard_input', (a) => seen.push(a));
    for (const launchPickerOpen of [true, false]) {
      const { ctx } = makeCtx({ currentGame: multiOptionGame(), state: { launchPickerOpen } });
      dispatchAction('rs', 'pad', ctx);
    }
    expect(seen).toEqual(['next', 'next']);
    for (const view of ['media', 'settings', 'account'] as const)
      dispatchAction('rs', 'pad', makeCtx({ state: { view } }).ctx);
    unsubscribe();
    expect(seen).toHaveLength(2);
  });

  it('keyboard Enter/Backspace map onto the same picker actions', () => {
    const { ctx, actions, startLaunchOrCountdown } = makeCtx({
      currentGame: multiOptionGame(),
      state: { launchPickerOpen: true },
    });
    dispatchAction('a', 'kb', ctx);
    expect(startLaunchOrCountdown).toHaveBeenCalledTimes(1);
    dispatchAction('b', 'kb', ctx);
    expect(actions.closeLaunchPicker).toHaveBeenCalledTimes(2);
  });
});

// ── konami advance ──────────────────────────────────────────────────────────

describe('konami FSM (UNIT-F-10)', () => {
  it('controller actions advance konami when not in pre-launch', () => {
    const { ctx, easterEggFound } = makeCtx({ advanceKonamiReturnValue: true });
    dispatchAction('a', 'pad', ctx);
    expect(easterEggFound).toHaveBeenCalledTimes(1);
  });

  it('controller B during the pre-launch countdown advances konami and cancels', () => {
    const { ctx, advanceKonami, cancelPreLaunch } = makeCtx({
      state: { launchingGame: makeGame() },
    });
    dispatchAction('b', 'pad', ctx);
    expect(advanceKonami).toHaveBeenCalledWith('b');
    expect(cancelPreLaunch).toHaveBeenCalledTimes(1);
  });

  it('other controller actions during the countdown leave konami untouched', () => {
    const { ctx, advanceKonami, cancelPreLaunch } = makeCtx({
      state: { launchingGame: makeGame() },
    });
    dispatchAction('a', 'pad', ctx);
    dispatchAction('nav_up', 'pad', ctx);
    expect(advanceKonami).not.toHaveBeenCalled();
    expect(cancelPreLaunch).not.toHaveBeenCalled();
  });

  it('keyboard only advances konami on nav_* actions', () => {
    const { ctx, advanceKonami } = makeCtx({ advanceKonamiReturnValue: false });
    dispatchAction('a', 'kb', ctx);
    expect(advanceKonami).not.toHaveBeenCalled();
    dispatchAction('nav_up', 'kb', ctx);
    expect(advanceKonami).toHaveBeenCalledWith('nav_up');
  });
});

// ── INPUT-77 media view dispatch ────────────────────────────────────────────

describe('media view (INPUT-77)', () => {
  it('B returns to main', () => {
    const { ctx, actions } = makeCtx({ state: { view: 'media' } });
    dispatchAction('b', 'pad', ctx);
    expect(actions.setView).toHaveBeenCalledWith('main');
  });

  it('nav_left/right cycles screenshots', () => {
    const { ctx, actions } = makeCtx({ state: { view: 'media' } });
    dispatchAction('nav_left', 'pad', ctx);
    dispatchAction('nav_right', 'pad', ctx);
    expect(actions.navigateScreenshot).toHaveBeenNthCalledWith(1, 'up');
    expect(actions.navigateScreenshot).toHaveBeenNthCalledWith(2, 'down');
  });
});

// ── in-game idle prompt (RT-33, RT-35) ──────────────────────────────────────

describe('in-game idle prompt', () => {
  function preconfiguredCtx(focusIndex: 0 | 1) {
    return makeCtx({
      state: { gameRunning: true, view: 'playing' },
      inGameIdlePromptActive: true,
      inGameIdleFocusIndex: focusIndex,
    });
  }

  it('A on focus=0 closes the game (IDLE-33)', () => {
    const { ctx, setInGameIdlePromptActive, doCloseGame } = preconfiguredCtx(0);
    dispatchAction('a', 'pad', ctx);
    expect(setInGameIdlePromptActive).toHaveBeenCalledWith(false);
    expect(doCloseGame).toHaveBeenCalledTimes(1);
  });

  it('A on focus=1 returns to game (IDLE-32)', () => {
    const { ctx, setInGameIdlePromptActive, resolveIngameIdlePrompt } = preconfiguredCtx(1);
    dispatchAction('a', 'pad', ctx);
    expect(setInGameIdlePromptActive).toHaveBeenCalledWith(false);
    expect(resolveIngameIdlePrompt).toHaveBeenCalledWith(false);
  });

  it('B is equivalent to "Return to Game" (IDLE-35)', () => {
    const { ctx, setInGameIdlePromptActive, resolveIngameIdlePrompt } = preconfiguredCtx(0);
    dispatchAction('b', 'pad', ctx);
    expect(setInGameIdlePromptActive).toHaveBeenCalledWith(false);
    expect(resolveIngameIdlePrompt).toHaveBeenCalledWith(false);
  });

  it('home is equivalent to "Return to Game" (IDLE-36)', () => {
    const { ctx, setInGameIdlePromptActive, resolveIngameIdlePrompt } = preconfiguredCtx(0);
    dispatchAction('home', 'pad', ctx);
    expect(setInGameIdlePromptActive).toHaveBeenCalledWith(false);
    expect(resolveIngameIdlePrompt).toHaveBeenCalledWith(false);
  });

  it('any input pauses the auto-close countdown', () => {
    const { ctx, setIdleCountdownActive } = makeCtx({
      state: { gameRunning: true, view: 'playing' },
      inGameIdlePromptActive: true,
      idleCountdownActive: true,
    });
    dispatchAction('nav_left', 'pad', ctx);
    expect(setIdleCountdownActive).toHaveBeenCalledWith(false);
  });
});

// ── Player: View opens the player panel, RT favourites ──────────────────────

const ada = { id: 'u1', name: 'Ada', image: null };

describe('player buttons', () => {
  it('View opens the player panel only when player sign-in is enabled', () => {
    const off = makeCtx();
    dispatchAction('view', 'pad', off.ctx);
    expect(off.actions.setView).not.toHaveBeenCalled();

    const on = makeCtx({ state: { player: { ...DEFAULT_PLAYER_STATE, enabled: true } } });
    dispatchAction('view', 'pad', on.ctx);
    expect(on.actions.setView).toHaveBeenCalledWith('account');
  });

  it('RT toggles the selected game for a signed-in player only', () => {
    const game = makeGame('hk');
    const guest = makeCtx({
      currentGame: game,
      state: { player: { ...DEFAULT_PLAYER_STATE, enabled: true } },
    });
    dispatchAction('rt', 'pad', guest.ctx);
    expect(guest.toggleFavorite).not.toHaveBeenCalled();

    const signedIn = makeCtx({
      currentGame: game,
      state: { player: { ...DEFAULT_PLAYER_STATE, enabled: true, info: ada } },
    });
    dispatchAction('rt', 'pad', signedIn.ctx);
    expect(signedIn.toggleFavorite).toHaveBeenCalledWith(game);
  });

  it('RT never makes a preview a favourite', () => {
    const { ctx, toggleFavorite } = makeCtx({
      currentGame: { ...makeGame('hk.preview'), preview: true },
      state: { player: { ...DEFAULT_PLAYER_STATE, enabled: true, info: ada } },
    });
    dispatchAction('rt', 'pad', ctx);
    expect(toggleFavorite).not.toHaveBeenCalled();
  });

  it('RT does nothing outside the carousel', () => {
    const { ctx, toggleFavorite } = makeCtx({
      state: { view: 'media', player: { ...DEFAULT_PLAYER_STATE, enabled: true, info: ada } },
    });
    dispatchAction('rt', 'pad', ctx);
    expect(toggleFavorite).not.toHaveBeenCalled();
  });

  it('in the panel, A signs a player out and B / View close it', () => {
    const player = { ...DEFAULT_PLAYER_STATE, enabled: true, info: ada };
    const panel = makeCtx({ state: { view: 'account', player } });
    dispatchAction('nav_left', 'pad', panel.ctx);
    expect(panel.actions.navigateCarousel).not.toHaveBeenCalled();
    dispatchAction('a', 'pad', panel.ctx);
    expect(panel.signOutPlayer).toHaveBeenCalledTimes(1);
    expect(panel.startLaunchOrCountdown).not.toHaveBeenCalled();

    for (const action of ['b', 'view'] as const) {
      const c = makeCtx({ state: { view: 'account', player } });
      dispatchAction(action, 'pad', c.ctx);
      expect(c.actions.setView).toHaveBeenCalledWith('main');
    }

    const guest = makeCtx({
      state: { view: 'account', player: { ...player, info: null } },
    });
    dispatchAction('a', 'pad', guest.ctx);
    expect(guest.signOutPlayer).not.toHaveBeenCalled();
  });

  describe('sign in before a launch', () => {
    const exe = (o: Partial<LaunchOption>) =>
      ({
        description: null,
        imageUrl: null,
        personalSave: false,
        type: 'executable',
        path: '/g/run',
        args: [],
        ...o,
      }) as LaunchOption;
    const challenge = (): Game => ({
      ...makeGame('race'),
      launchOptions: [
        exe({ label: 'Free run' }),
        exe({ label: 'Time trial', leaderboard: 'board-1', signIn: 'suggested' }),
        exe({ label: 'Tournament', signIn: 'required' }),
      ],
    });
    const guest = { ...DEFAULT_PLAYER_STATE, enabled: true };

    it.each([
      [1, true],
      [2, false],
    ])('A on option %i asks a guest to sign in first (guest play: %s)', (index, allowed) => {
      const game = challenge();
      const { ctx, actions, startLaunchOrCountdown } = makeCtx({
        currentGame: game,
        state: { launchPickerOpen: true, selectedLaunchOptionIndex: index, player: guest },
      });
      dispatchAction('a', 'pad', ctx);
      expect(actions.askSignInToLaunch).toHaveBeenCalledWith({
        gameId: 'race',
        optionIndex: index,
        slot: null,
        guest: allowed,
      });
      expect(actions.closeLaunchPicker).not.toHaveBeenCalled();
      expect(startLaunchOrCountdown).not.toHaveBeenCalled();
    });

    it('A launches straight away for a signed-in player, or an option that asks nobody', () => {
      const game = challenge();
      const signedIn = makeCtx({
        currentGame: game,
        state: {
          launchPickerOpen: true,
          selectedLaunchOptionIndex: 1,
          player: { ...guest, info: ada },
        },
      });
      dispatchAction('a', 'pad', signedIn.ctx);
      expect(signedIn.startLaunchOrCountdown).toHaveBeenCalledWith(game, 1, null);

      const free = makeCtx({
        currentGame: game,
        state: { launchPickerOpen: true, selectedLaunchOptionIndex: 0, player: guest },
      });
      dispatchAction('a', 'pad', free.ctx);
      expect(free.startLaunchOrCountdown).toHaveBeenCalledWith(game, 0, null);
      expect(free.actions.askSignInToLaunch).not.toHaveBeenCalled();
    });

    it('A on a single-option game asks too', () => {
      const game: Game = { ...makeGame('race'), launchOptions: challenge().launchOptions.slice(2) };
      const { ctx, actions, startLaunchOrCountdown } = makeCtx({
        currentGame: game,
        state: { player: guest },
      });
      dispatchAction('a', 'pad', ctx);
      expect(actions.askSignInToLaunch).toHaveBeenCalledWith(
        expect.objectContaining({ optionIndex: 0, guest: false }),
      );
      expect(startLaunchOrCountdown).not.toHaveBeenCalled();
    });

    it('X in the panel plays as a guest only where the option allows it', () => {
      const game = challenge();
      const pending = { gameId: 'race', optionIndex: 1, slot: null, guest: true };
      const allowed = makeCtx({
        state: { view: 'account', player: guest, games: [game], signInToLaunch: pending },
      });
      dispatchAction('x', 'pad', allowed.ctx);
      expect(allowed.actions.setView).toHaveBeenCalledWith('main');
      expect(allowed.actions.closeLaunchPicker).toHaveBeenCalled();
      expect(allowed.startLaunchOrCountdown).toHaveBeenCalledWith(game, 1, null);

      const required = makeCtx({
        state: {
          view: 'account',
          player: guest,
          games: [game],
          signInToLaunch: { ...pending, optionIndex: 2, guest: false },
        },
      });
      dispatchAction('x', 'pad', required.ctx);
      expect(required.startLaunchOrCountdown).not.toHaveBeenCalled();
      expect(required.actions.setView).not.toHaveBeenCalled();

      const plain = makeCtx({ state: { view: 'account', player: guest, games: [game] } });
      dispatchAction('x', 'pad', plain.ctx);
      expect(plain.startLaunchOrCountdown).not.toHaveBeenCalled();
    });
  });
});

describe('usage counters', () => {
  let counted: string[];
  beforeEach(() => {
    counted = [];
    configureUsage((counts) => {
      for (const c of counts) counted.push(c.dim ? `${c.kind}:${c.dim}` : c.kind);
    });
  });
  afterEach(() => configureUsage(null));

  it('counts a category switch that happened, by its id, but never the Preview tab', () => {
    const state = makeState();
    switchCategory(state, () => {
      state.selectedCategoryId = 'retro';
    });
    // Locked to its category: the bumper changes nothing.
    switchCategory(state, () => {});
    switchCategory(state, () => {
      state.selectedCategoryId = PREVIEW_CATEGORY_ID;
    });
    flushUsage();
    expect(counted).toEqual(['category_open:retro']);
  });

  it('counts the favourite button of a guest, and the in-game menu being opened', () => {
    dispatchAction('rt', 'pad', makeCtx().ctx);
    dispatchAction(
      'home',
      'pad',
      makeCtx({ state: { gameRunning: true, runningGameId: 'celeste' } }).ctx,
    );
    flushUsage();
    expect(counted).toEqual(['favorite:guest', 'ingame_menu:opened']);
  });

  it('counts playing as a guest instead of signing in as that, not as leaving', () => {
    const { ctx } = makeCtx({
      state: {
        view: 'account',
        signInToLaunch: { gameId: 'celeste', optionIndex: 0, slot: null, guest: true },
      },
    });
    signInFunnel.opened(true);
    startSignInLaunch(ctx);
    // The panel closes right after.
    signInFunnel.closed();
    flushUsage();
    expect(counted).toEqual(['signin:opened_for_launch', 'signin:guest']);
  });
});
