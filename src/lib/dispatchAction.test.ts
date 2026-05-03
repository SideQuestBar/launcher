// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-08 - `dispatchAction` gating order. Drives the full input matrix
// from `docs/TEST_PLAN.md` § 9.4 (INPUT-70..INPUT-77) with stub callbacks.
//
// The dispatcher receives every keyboard and controller event in the
// launcher and routes to one of: idle dismiss → in-game idle prompt →
// easter-egg → close-confirm → playing menu → konami → pre-launch countdown
// → main switch. Each gate short-circuits the next, and the test matrix
// here pins that ordering down so refactors can't accidentally re-order
// the checks.

import { describe, expect, it, vi } from 'vitest';
import type { LauncherActions, LauncherState } from '../store';
import type { Game, PlayingPhase, PlayingSubView, UiConfig } from '../types';
import { type DispatchContext, dispatchAction } from './dispatchAction';

const makeUiConfig = (): UiConfig => ({
  languages: null,
  allowVolumeControl: true,
  allowRestart: true,
  allowRestartLauncher: true,
  allowShutdown: true,
  enableProfiles: false,
  showClock: false,
  timeFormat: '24h',
  uiScale: 1.0,
  launchDelaySecs: 5,
  enablePlaytimeTracking: false,
  idleMode: {
    idleTimeoutSecs: 0,
    startDelaySecs: 0,
    slideDurationSecs: 30,
    bottomLabel: '',
    autoCloseCountdownSecs: 120,
    postLaunchGraceSecs: 300,
  },
  inGameMenu: { showSettings: true, showHelp: true, showAboutGame: true },
  notch: null,
});

const makeGame = (id = 'celeste'): Game => ({
  id,
  title: id,
  developer: 'Test',
  players: '1',
  country: 'US',
  releaseDate: '2024',
  screenshotUrls: [],
  categoryId: 'arcade',
  launcher: { type: 'executable', path: '/bin/true', args: [] },
  description: ['a'],
});

const makeState = (overrides: Partial<LauncherState> = {}): LauncherState => ({
  view: 'main',
  games: [makeGame()],
  categories: [{ id: 'arcade', label: 'Arcade', sortOrder: 0 }],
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
  launchingGame: null,
  launching: false,
  ingameMenuActive: false,
  playtimes: {},
  idleActive: false,
  ...overrides,
});

const makeActions = (): LauncherActions => ({
  setView: vi.fn(),
  setData: vi.fn(),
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
  setLaunchingGame: vi.fn(),
  setLaunching: vi.fn(),
  setIngameMenuActive: vi.fn(),
  setPlaytimes: vi.fn(),
  setIdleActive: vi.fn(),
});

interface CtxBag {
  ctx: DispatchContext;
  state: LauncherState;
  actions: LauncherActions;
  closeConfirmActive: ReturnType<typeof vi.fn>;
  inGameIdlePromptActive: ReturnType<typeof vi.fn>;
  idleCountdownActive: ReturnType<typeof vi.fn>;
  playingMenuActive: ReturnType<typeof vi.fn>;
  playingSubView: ReturnType<typeof vi.fn>;
  playingMenuIndex: ReturnType<typeof vi.fn>;
  closeConfirmFocusIndex: ReturnType<typeof vi.fn>;
  inGameIdleFocusIndex: ReturnType<typeof vi.fn>;
  playingPhase: ReturnType<typeof vi.fn>;
  currentGame: ReturnType<typeof vi.fn>;
  playingMenuItems: ReturnType<typeof vi.fn>;
  idleCurrentGameId: ReturnType<typeof vi.fn>;
  idleDismissedAt: ReturnType<typeof vi.fn>;
  startLaunchOrCountdown: ReturnType<typeof vi.fn>;
  cancelPreLaunch: ReturnType<typeof vi.fn>;
  doCloseGame: ReturnType<typeof vi.fn>;
  resolveIngameIdlePrompt: ReturnType<typeof vi.fn>;
  returnToGame: ReturnType<typeof vi.fn>;
  handlePlayingMenuItem: ReturnType<typeof vi.fn>;
  advanceKonami: ReturnType<typeof vi.fn>;
  openSettingsAt: ReturnType<typeof vi.fn>;
  setIdleDismissedAt: ReturnType<typeof vi.fn>;
  setLastInputAt: ReturnType<typeof vi.fn>;
  setCloseConfirmActive: ReturnType<typeof vi.fn>;
  setCloseConfirmFocusIndex: ReturnType<typeof vi.fn>;
  setInGameIdlePromptActive: ReturnType<typeof vi.fn>;
  setInGameIdleFocusIndex: ReturnType<typeof vi.fn>;
  setIdleCountdownActive: ReturnType<typeof vi.fn>;
  setPlayingMenuActive: ReturnType<typeof vi.fn>;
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
    playingMenuActive?: boolean;
    playingMenuIndex?: number;
    playingSubView?: PlayingSubView;
    idleDismissedAt?: number;
    idleDismissCooldownMs?: number;
    idleCurrentGameId?: string | null;
    playingPhase?: PlayingPhase;
    currentGame?: Game | undefined;
    playingMenuItems?: { id: string }[];
    advanceKonamiReturnValue?: boolean;
  } = {},
): CtxBag {
  const state = makeState(overrides.state);
  const actions = makeActions();
  const bag = {
    closeConfirmActive: vi.fn(() => overrides.closeConfirmActive ?? false),
    inGameIdlePromptActive: vi.fn(() => overrides.inGameIdlePromptActive ?? false),
    idleCountdownActive: vi.fn(() => overrides.idleCountdownActive ?? false),
    playingMenuActive: vi.fn(() => overrides.playingMenuActive ?? false),
    playingSubView: vi.fn(() => overrides.playingSubView ?? null),
    playingMenuIndex: vi.fn(() => overrides.playingMenuIndex ?? 0),
    closeConfirmFocusIndex: vi.fn(() => overrides.closeConfirmFocusIndex ?? 0),
    inGameIdleFocusIndex: vi.fn(() => overrides.inGameIdleFocusIndex ?? 1),
    playingPhase: vi.fn(() => overrides.playingPhase ?? ('playing' as PlayingPhase)),
    currentGame: vi.fn(() => overrides.currentGame ?? makeGame()),
    playingMenuItems: vi.fn(() => overrides.playingMenuItems ?? [{ id: 'resume' }]),
    idleCurrentGameId: vi.fn(() => overrides.idleCurrentGameId ?? null),
    idleDismissedAt: vi.fn(() => overrides.idleDismissedAt ?? 0),
    startLaunchOrCountdown: vi.fn(),
    cancelPreLaunch: vi.fn(),
    doCloseGame: vi.fn(),
    resolveIngameIdlePrompt: vi.fn(),
    returnToGame: vi.fn(),
    handlePlayingMenuItem: vi.fn(),
    advanceKonami: vi.fn(() => overrides.advanceKonamiReturnValue ?? false),
    openSettingsAt: vi.fn(),
    setIdleDismissedAt: vi.fn(),
    setLastInputAt: vi.fn(),
    setCloseConfirmActive: vi.fn(),
    setCloseConfirmFocusIndex: vi.fn(),
    setInGameIdlePromptActive: vi.fn(),
    setInGameIdleFocusIndex: vi.fn(),
    setIdleCountdownActive: vi.fn(),
    setPlayingMenuActive: vi.fn(),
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
    playingMenuActive: bag.playingMenuActive,
    playingMenuIndex: bag.playingMenuIndex,
    playingSubView: bag.playingSubView,
    idleDismissedAt: bag.idleDismissedAt,
    idleDismissCooldownMs: overrides.idleDismissCooldownMs ?? 500,
    idleCurrentGameId: bag.idleCurrentGameId,
    playingPhase: bag.playingPhase,
    currentGame: bag.currentGame,
    playingMenuItems: bag.playingMenuItems as unknown as DispatchContext['playingMenuItems'],
    setIdleDismissedAt: bag.setIdleDismissedAt,
    setLastInputAt: bag.setLastInputAt,
    setCloseConfirmActive: bag.setCloseConfirmActive,
    setCloseConfirmFocusIndex: bag.setCloseConfirmFocusIndex,
    setInGameIdlePromptActive: bag.setInGameIdlePromptActive,
    setInGameIdleFocusIndex: bag.setInGameIdleFocusIndex,
    setIdleCountdownActive: bag.setIdleCountdownActive,
    setPlayingMenuActive: bag.setPlayingMenuActive,
    setPlayingMenuIndex: bag.setPlayingMenuIndex,
    setPlayingSubView: bag.setPlayingSubView,
    startLaunchOrCountdown: bag.startLaunchOrCountdown,
    cancelPreLaunch: bag.cancelPreLaunch,
    doCloseGame: bag.doCloseGame,
    resolveIngameIdlePrompt: bag.resolveIngameIdlePrompt,
    returnToGame: bag.returnToGame,
    handlePlayingMenuItem: bag.handlePlayingMenuItem,
    advanceKonami: bag.advanceKonami,
    openSettingsAt: bag.openSettingsAt,
  };
  return { ctx, state, actions, ...bag };
}

// ── INPUT-70 idle gate ──────────────────────────────────────────────────────

describe('idle gating (INPUT-70)', () => {
  it('any input dismisses idle and is swallowed', () => {
    const { ctx, actions, setIdleDismissedAt, setLastInputAt } = makeCtx({
      state: { idleActive: true },
    });
    dispatchAction('nav_right', 'pad', ctx);
    expect(actions.setIdleActive).toHaveBeenCalledWith(false);
    expect(setIdleDismissedAt).toHaveBeenCalledTimes(1);
    expect(setLastInputAt).toHaveBeenCalledTimes(1);
    expect(actions.navigateCarousel).not.toHaveBeenCalled();
  });

  it('seeds carousel selection to the idle slideshow game if known', () => {
    const { ctx, actions } = makeCtx({
      state: { idleActive: true },
      idleCurrentGameId: 'celeste',
    });
    dispatchAction('a', 'pad', ctx);
    expect(actions.selectGameById).toHaveBeenCalledWith('celeste');
  });

  it('inputs within the post-dismiss cooldown are dropped silently', () => {
    const now = Date.now();
    const { ctx, actions } = makeCtx({
      idleDismissedAt: now,
      idleDismissCooldownMs: 500,
    });
    dispatchAction('a', 'pad', ctx);
    expect(actions.navigateCarousel).not.toHaveBeenCalled();
    expect(ctx.startLaunchOrCountdown).not.toHaveBeenCalled();
  });
});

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
  it('A on focus=0 (Close Game) fires doCloseGame', () => {
    const { ctx, setCloseConfirmActive, doCloseGame } = makeCtx({
      closeConfirmActive: true,
      closeConfirmFocusIndex: 0,
    });
    dispatchAction('a', 'pad', ctx);
    expect(setCloseConfirmActive).toHaveBeenCalledWith(false);
    expect(doCloseGame).toHaveBeenCalledTimes(1);
  });

  it('A on focus=1 (Cancel) closes dialog without closing game', () => {
    const { ctx, setCloseConfirmActive, doCloseGame } = makeCtx({
      closeConfirmActive: true,
      closeConfirmFocusIndex: 1,
    });
    dispatchAction('a', 'pad', ctx);
    expect(setCloseConfirmActive).toHaveBeenCalledWith(false);
    expect(doCloseGame).not.toHaveBeenCalled();
  });

  it('home is treated as cancel (INPUT-72: home === b in this state)', () => {
    const { ctx, setCloseConfirmActive, doCloseGame } = makeCtx({
      closeConfirmActive: true,
    });
    dispatchAction('home', 'pad', ctx);
    expect(setCloseConfirmActive).toHaveBeenCalledWith(false);
    expect(doCloseGame).not.toHaveBeenCalled();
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
      playingMenuActive: true,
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
    const { ctx, setPlayingMenuActive, setPlayingSubView, returnToGame } = inGameMenuCtx();
    dispatchAction('b', 'pad', ctx);
    expect(setPlayingMenuActive).toHaveBeenCalledWith(false);
    expect(setPlayingSubView).toHaveBeenCalledWith(null);
    expect(returnToGame).toHaveBeenCalledTimes(1);
  });

  it('home is treated as "return to game" - does not bounce back into Settings', () => {
    const { ctx, setPlayingMenuActive, returnToGame, actions } = inGameMenuCtx();
    dispatchAction('home', 'pad', ctx);
    expect(setPlayingMenuActive).toHaveBeenCalledWith(false);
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

  it('completing the sequence routes to the easter-egg view', () => {
    const { ctx, actions } = makeCtx({ advanceKonamiReturnValue: true });
    dispatchAction('a', 'pad', ctx);
    expect(actions.setView).toHaveBeenCalledWith('easter-egg');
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
    const { ctx, startLaunchOrCountdown } = makeCtx({ currentGame: game });
    dispatchAction('a', 'pad', ctx);
    expect(startLaunchOrCountdown).toHaveBeenCalledWith(game);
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
    const { ctx, actions, setPlayingMenuActive, setPlayingMenuIndex } = makeCtx({
      state: {
        gameRunning: true,
        ingameMenuActive: false,
        view: 'playing',
      },
    });
    dispatchAction('home', 'pad', ctx);
    expect(actions.setIngameMenuActive).toHaveBeenCalledWith(true);
    expect(setPlayingMenuActive).toHaveBeenCalledWith(true);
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

// ── konami advance ──────────────────────────────────────────────────────────

describe('konami FSM (UNIT-F-10)', () => {
  it('controller actions advance konami when not in pre-launch', () => {
    const { ctx, actions } = makeCtx({ advanceKonamiReturnValue: true });
    dispatchAction('a', 'pad', ctx);
    expect(actions.setView).toHaveBeenCalledWith('easter-egg');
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
