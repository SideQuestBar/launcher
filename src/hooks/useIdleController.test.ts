// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-13 - `useIdleController` interval logic. Drives the idle-mode
// decision matrix (IDLE-04, IDLE-05, IDLE-07, IDLE-30, IDLE-37,
// IDLE-37a/b, IDLE-37c). The hook itself is just a 2-second
// `setInterval` - the test mocks `vi.useFakeTimers()` and feeds in a
// controllable `lastInputAt` accessor so we can deterministically step over
// the idle threshold.

import { invoke } from '@tauri-apps/api/core';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { LauncherActions, LauncherState } from '../store';
import { DEFAULT_PLAYER_STATE, DEFAULT_UI_CONFIG, type Game, type UiConfig } from '../types';
import { type UseIdleControllerArgs, useIdleController } from './useIdleController';

// `vi.mock` is hoisted by Vitest to the top of the module, so the import
// above resolves to the stubbed module.
vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn().mockResolvedValue(undefined),
}));

const makeUiConfig = (overrides: Partial<UiConfig['idleMode']> = {}): UiConfig => ({
  ...DEFAULT_UI_CONFIG,
  idleMode: {
    ...DEFAULT_UI_CONFIG.idleMode,
    idleTimeoutSecs: 30,
    ...overrides,
  },
});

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

interface ArgsBag {
  args: UseIdleControllerArgs;
  state: LauncherState;
  actions: LauncherActions;
  lastInputAt: ReturnType<typeof vi.fn>;
  closeConfirmActive: ReturnType<typeof vi.fn>;
  closingGame: ReturnType<typeof vi.fn>;
  inGameIdlePromptActive: ReturnType<typeof vi.fn>;
  idleCountdownActive: ReturnType<typeof vi.fn>;
  gameStartedAt: ReturnType<typeof vi.fn>;
  setCloseConfirmActive: ReturnType<typeof vi.fn>;
  setIdleCountdownActive: ReturnType<typeof vi.fn>;
  setInGameIdleFocusIndex: ReturnType<typeof vi.fn>;
  setIdlePromptOpenedOverMenu: ReturnType<typeof vi.fn>;
  setInGameIdlePromptActive: ReturnType<typeof vi.fn>;
}

function makeArgs(
  overrides: {
    state?: Partial<LauncherState>;
    lastInputAt?: number;
    closeConfirmActive?: boolean;
    closingGame?: boolean;
    inGameIdlePromptActive?: boolean;
    idleCountdownActive?: boolean;
    gameStartedAt?: number;
  } = {},
): ArgsBag {
  const state = makeState(overrides.state);
  const actions = makeActions();
  const bag = {
    lastInputAt: vi.fn(() => overrides.lastInputAt ?? 0),
    closeConfirmActive: vi.fn(() => overrides.closeConfirmActive ?? false),
    closingGame: vi.fn(() => overrides.closingGame ?? false),
    inGameIdlePromptActive: vi.fn(() => overrides.inGameIdlePromptActive ?? false),
    idleCountdownActive: vi.fn(() => overrides.idleCountdownActive ?? false),
    gameStartedAt: vi.fn(() => overrides.gameStartedAt ?? 0),
    setCloseConfirmActive: vi.fn(),
    setIdleCountdownActive: vi.fn(),
    setInGameIdleFocusIndex: vi.fn(),
    setIdlePromptOpenedOverMenu: vi.fn(),
    setInGameIdlePromptActive: vi.fn(),
  };
  const args: UseIdleControllerArgs = {
    state,
    actions,
    lastInputAt: bag.lastInputAt,
    closeConfirmActive: bag.closeConfirmActive,
    closingGame: bag.closingGame,
    inGameIdlePromptActive: bag.inGameIdlePromptActive,
    idleCountdownActive: bag.idleCountdownActive,
    gameStartedAt: bag.gameStartedAt,
    setCloseConfirmActive: bag.setCloseConfirmActive,
    setIdleCountdownActive: bag.setIdleCountdownActive,
    setInGameIdleFocusIndex: bag.setInGameIdleFocusIndex,
    setIdlePromptOpenedOverMenu: bag.setIdlePromptOpenedOverMenu,
    setInGameIdlePromptActive: bag.setInGameIdlePromptActive,
  };
  return { args, state, actions, ...bag };
}

describe('useIdleController', () => {
  let perfNow: ReturnType<typeof vi.spyOn>;
  const cleanups: Array<() => void> = [];

  beforeEach(() => {
    vi.useFakeTimers();
    // `performance.now()` drives the idle delta. Anchor it at zero so the
    // tests can advance it deterministically without worrying about the
    // baseline epoch.
    perfNow = vi.spyOn(performance, 'now').mockReturnValue(0);
    vi.mocked(invoke).mockClear();
  });

  afterEach(() => {
    while (cleanups.length) cleanups.pop()?.();
    perfNow.mockRestore();
    vi.useRealTimers();
  });

  function start(bag: ArgsBag): () => void {
    const cleanup = useIdleController(bag.args);
    cleanups.push(cleanup);
    return cleanup;
  }

  // IDLE-07: idleTimeoutSecs=0 disables idle handling entirely.
  it('does not fire when idleTimeoutSecs <= 0', () => {
    const bag = makeArgs({
      state: { uiConfig: makeUiConfig({ idleTimeoutSecs: 0 }) },
    });
    start(bag);
    // Pretend we've been idle for an hour.
    perfNow.mockReturnValue(60 * 60 * 1000);
    vi.advanceTimersByTime(10_000);
    expect(bag.actions.setIdleActive).not.toHaveBeenCalled();
    expect(bag.setInGameIdlePromptActive).not.toHaveBeenCalled();
  });

  // IDLE-05: locked launcher suppresses idle-mode entirely.
  it('does not fire when launcher is locked', () => {
    const bag = makeArgs({
      state: { locked: true },
    });
    start(bag);
    perfNow.mockReturnValue(60 * 1000);
    vi.advanceTimersByTime(10_000);
    expect(bag.actions.setIdleActive).not.toHaveBeenCalled();
  });

  it.each([
    ['prompt over a paused game', { gameRunning: true, view: 'playing' }, 'gameStartedAt'],
    ['slideshow', { gameRunning: false }, null],
  ] as const)('starts counting anew when the launcher is unlocked: %s', (_, state, game) => {
    const bag = makeArgs({ state: { ...state, locked: true }, gameStartedAt: game ? 1 : 0 });
    const fired = game ? bag.setInGameIdlePromptActive : bag.actions.setIdleActive;
    start(bag);
    // Locked for an hour.
    perfNow.mockReturnValue(3_600_000);
    vi.advanceTimersByTime(2_000);
    bag.state.locked = false;
    perfNow.mockReturnValue(3_629_000);
    vi.advanceTimersByTime(2_000);
    expect(fired).not.toHaveBeenCalled();
    perfNow.mockReturnValue(3_631_000);
    vi.advanceTimersByTime(2_000);
    expect(fired).toHaveBeenCalledWith(true);
  });

  // IDLE-01: slideshow fires after idleTimeoutSecs of inactivity when no
  // game is running.
  it('fires the slideshow when no game is running and idle threshold passed', () => {
    const bag = makeArgs({ state: { gameRunning: false } });
    start(bag);
    // Idle threshold is 30s; advance the monotonic clock past it.
    perfNow.mockReturnValue(31_000);
    vi.advanceTimersByTime(2_000);
    expect(bag.actions.setIdleActive).toHaveBeenCalledWith(true);
  });

  // IDLE-08-ish: slideshow does NOT fire if only_game is set (the
  // screensaver would just show the same slide on repeat).
  it('does not fire slideshow when onlyGameId is set', () => {
    const bag = makeArgs({
      state: { gameRunning: false, onlyGameId: 'celeste' },
    });
    start(bag);
    perfNow.mockReturnValue(31_000);
    vi.advanceTimersByTime(2_000);
    expect(bag.actions.setIdleActive).not.toHaveBeenCalled();
  });

  // Regression: with a category locked over MQTT the slideshow may only
  // run if that category actually has games - otherwise it would either
  // show nothing or (before the fix) leak games from other categories.
  it('does not fire slideshow when the locked category has no games', () => {
    const bag = makeArgs({
      state: { gameRunning: false, lockedCategoryId: 'empty' },
    });
    start(bag);
    perfNow.mockReturnValue(31_000);
    vi.advanceTimersByTime(2_000);
    expect(bag.actions.setIdleActive).not.toHaveBeenCalled();
  });

  it('fires the slideshow when the locked category still has games', () => {
    const bag = makeArgs({
      state: { gameRunning: false, lockedCategoryId: 'arcade' },
    });
    start(bag);
    perfNow.mockReturnValue(31_000);
    vi.advanceTimersByTime(2_000);
    expect(bag.actions.setIdleActive).toHaveBeenCalledWith(true);
  });

  // Slideshow suppressed in media / easter-egg views.
  it('does not fire slideshow while the media overlay is up', () => {
    const bag = makeArgs({ state: { view: 'media' } });
    start(bag);
    perfNow.mockReturnValue(31_000);
    vi.advanceTimersByTime(2_000);
    expect(bag.actions.setIdleActive).not.toHaveBeenCalled();
  });

  it('does not fire slideshow while the easter-egg view is active', () => {
    const bag = makeArgs({ state: { view: 'easter-egg' } });
    start(bag);
    perfNow.mockReturnValue(31_000);
    vi.advanceTimersByTime(2_000);
    expect(bag.actions.setIdleActive).not.toHaveBeenCalled();
  });

  it('gives a sign-in on the phone five minutes', () => {
    const bag = makeArgs({ state: { view: 'account' } });
    start(bag);
    perfNow.mockReturnValue(299_000);
    vi.advanceTimersByTime(2_000);
    expect(bag.actions.setIdleActive).not.toHaveBeenCalled();
    // Nobody came back from their phone: the panel goes, the slideshow starts.
    perfNow.mockReturnValue(301_000);
    vi.advanceTimersByTime(2_000);
    expect(bag.actions.setView).toHaveBeenCalledWith('main');
    expect(bag.actions.setIdleActive).toHaveBeenCalledWith(true);
  });

  it('closes the panel of a signed-in player after the usual time', () => {
    const info = { id: 'p1', name: 'Ada', image: null };
    const bag = makeArgs({
      state: { view: 'account', player: { ...DEFAULT_PLAYER_STATE, info } },
    });
    start(bag);
    perfNow.mockReturnValue(31_000);
    vi.advanceTimersByTime(2_000);
    expect(bag.actions.setView).toHaveBeenCalledWith('main');
    expect(bag.actions.setIdleActive).toHaveBeenCalledWith(true);
  });

  // IDLE-30: in-game idle prompt fires when game is running + idle +
  // outside the post-launch grace window.
  it('fires the in-game idle prompt when game running, idle, past grace', () => {
    const bag = makeArgs({
      state: { gameRunning: true, view: 'playing' },
      gameStartedAt: 1, // far in the past (grace is 300s)
    });
    start(bag);
    // Monotonic clock 10 minutes in - well past the 300 s grace window.
    perfNow.mockReturnValue(10 * 60 * 1000);
    vi.advanceTimersByTime(2_000);
    expect(bag.setInGameIdlePromptActive).toHaveBeenCalledWith(true);
    expect(bag.setIdleCountdownActive).toHaveBeenCalledWith(true);
    expect(bag.setInGameIdleFocusIndex).toHaveBeenCalledWith(1);
    expect(invoke).toHaveBeenCalledWith('trigger_ingame_idle_prompt');
  });

  it('replaces an unanswered "Exit game?" or "Restart game?" with the prompt', () => {
    const bag = makeArgs({
      state: { gameRunning: true, view: 'playing', ingameMenuActive: true },
      gameStartedAt: 1,
      closeConfirmActive: true,
    });
    start(bag);
    perfNow.mockReturnValue(10 * 60 * 1000);
    vi.advanceTimersByTime(2_000);
    expect(bag.setCloseConfirmActive).toHaveBeenCalledWith(false);
    expect(bag.setInGameIdlePromptActive).toHaveBeenCalledWith(true);
    expect(bag.setIdlePromptOpenedOverMenu).toHaveBeenCalledWith(true);
    expect(invoke).toHaveBeenCalledWith('trigger_ingame_idle_prompt');
  });

  // IDLE-37a: post-launch grace suppresses the prompt while a game is
  // still inside its loading window.
  it('suppresses the in-game idle prompt during the post-launch grace period', () => {
    // Grace window 300s; the game started 1s ago on the monotonic clock.
    const bag = makeArgs({
      state: { gameRunning: true, view: 'playing' },
      gameStartedAt: 30_000,
    });
    start(bag);
    perfNow.mockReturnValue(31_000);
    vi.advanceTimersByTime(2_000);
    expect(bag.setInGameIdlePromptActive).not.toHaveBeenCalled();
    expect(invoke).not.toHaveBeenCalled();
  });

  // IDLE re-arm: prompt already up, user gave input then went idle again
  // → re-arm the countdown without re-emitting the trigger event.
  it('re-arms the auto-close countdown when the prompt is already up', () => {
    const bag = makeArgs({
      state: { gameRunning: true, view: 'playing' },
      gameStartedAt: 1,
      inGameIdlePromptActive: true,
      idleCountdownActive: false, // paused by prior input
    });
    start(bag);
    perfNow.mockReturnValue(31_000);
    vi.advanceTimersByTime(2_000);
    expect(bag.setIdleCountdownActive).toHaveBeenCalledWith(true);
    expect(bag.setInGameIdleFocusIndex).toHaveBeenCalledWith(1);
    // The prompt-trigger Tauri command must NOT be re-invoked when the
    // prompt is already on screen - it's a re-arm, not a fresh open.
    expect(invoke).not.toHaveBeenCalled();
  });

  it('does not double-arm when prompt is up AND countdown already active', () => {
    const bag = makeArgs({
      state: { gameRunning: true, view: 'playing' },
      gameStartedAt: 1,
      inGameIdlePromptActive: true,
      idleCountdownActive: true,
    });
    start(bag);
    perfNow.mockReturnValue(31_000);
    vi.advanceTimersByTime(2_000);
    expect(bag.setIdleCountdownActive).not.toHaveBeenCalled();
    expect(bag.setInGameIdleFocusIndex).not.toHaveBeenCalled();
  });

  // Cleanup function actually clears the interval.
  it('cleanup function stops the interval', () => {
    const bag = makeArgs();
    const cleanup = start(bag);
    // Tear down before advancing past the idle threshold.
    cleanup();
    perfNow.mockReturnValue(60_000);
    vi.advanceTimersByTime(10_000);
    expect(bag.actions.setIdleActive).not.toHaveBeenCalled();
    // Pop our manual cleanup ref so afterEach doesn't double-clear.
    const idx = cleanups.indexOf(cleanup);
    if (idx >= 0) cleanups.splice(idx, 1);
  });
});
