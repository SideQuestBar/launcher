// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-16 - `useGameLifecycle` start/stop teardown. `game_started` records
// the launch instant and flips the running flags; `game_stopped` tears down
// every session-scoped signal and either re-arms the slideshow (idle
// auto-close path) or bumps the idle clock (user-driven return).

import { listen } from '@tauri-apps/api/event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { log } from '../lib/log';
import type { LauncherActions, LauncherState } from '../store';
import { DEFAULT_PLAYER_STATE, DEFAULT_UI_CONFIG, type UiConfig } from '../types';
import { type UseGameLifecycleArgs, useGameLifecycle } from './useGameLifecycle';

vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn() }));
vi.mock('../lib/log', () => ({
  log: { info: vi.fn(), warn: vi.fn(), error: vi.fn(), debug: vi.fn() },
  logError: vi.fn(),
}));

const makeUiConfig = (idleOverrides: Partial<UiConfig['idleMode']> = {}): UiConfig => ({
  ...DEFAULT_UI_CONFIG,
  idleMode: { ...DEFAULT_UI_CONFIG.idleMode, idleTimeoutSecs: 30, ...idleOverrides },
});

const makeState = (overrides: Partial<LauncherState> = {}): LauncherState => ({
  view: 'playing',
  games: [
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
          type: 'executable',
          path: '/bin/true',
          args: [],
        },
      ],
      controllerLayout: {},
      description: ['x'],
    },
  ],
  categories: [{ id: 'arcade', label: 'Arcade', gameIds: ['celeste'] }],
  selectedCategoryId: 'arcade',
  selectedGameIndex: 0,
  selectedScreenshotIndex: 0,
  controllerCount: 1,
  gameRunning: true,
  runningGameId: 'celeste',
  locked: false,
  onlyGameId: null,
  lockedCategoryId: null,
  uiConfig: makeUiConfig(),
  launchPickerOpen: false,
  selectedLaunchOptionIndex: 0,
  launchingGame: null,
  launchingOptionIndex: 0,
  launching: false,
  ingameMenuActive: false,
  playtimes: {},
  idleActive: false,
  player: DEFAULT_PLAYER_STATE,
  signInToLaunch: null,
  ...overrides,
});

const makeActions = (): LauncherActions =>
  ({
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
  }) as LauncherActions;

type Handler = (e: { payload: unknown }) => void;

interface Bag {
  args: UseGameLifecycleArgs;
  actions: LauncherActions;
  handlers: Map<string, Handler>;
  unlisten: ReturnType<typeof vi.fn>;
  spies: {
    setGameStartedAt: ReturnType<typeof vi.fn>;
    setRestartable: ReturnType<typeof vi.fn>;
    setStartedOption: ReturnType<typeof vi.fn>;
    setCloseConfirmActive: ReturnType<typeof vi.fn>;
    setInGameIdlePromptActive: ReturnType<typeof vi.fn>;
    setIdleCountdownActive: ReturnType<typeof vi.fn>;
    setIdlePromptOpenedOverMenu: ReturnType<typeof vi.fn>;
    setClosingGame: ReturnType<typeof vi.fn>;
    endPlaytime: ReturnType<typeof vi.fn>;
    setClosedByIdle: ReturnType<typeof vi.fn>;
    bumpLastInput: ReturnType<typeof vi.fn>;
    refetchPlaytimes: ReturnType<typeof vi.fn>;
    clearCloseTimeout: ReturnType<typeof vi.fn>;
    onProgressSaved: ReturnType<typeof vi.fn>;
    onLaunchFailed: ReturnType<typeof vi.fn>;
  };
}

function makeBag(opts: { state?: Partial<LauncherState>; closedByIdle?: boolean } = {}): Bag {
  const actions = makeActions();
  const handlers = new Map<string, Handler>();
  const unlisten = vi.fn();
  vi.mocked(listen).mockImplementation((name, handler) => {
    handlers.set(name as string, handler as unknown as Handler);
    return Promise.resolve(unlisten);
  });
  const spies = {
    setGameStartedAt: vi.fn(),
    setRestartable: vi.fn(),
    setStartedOption: vi.fn(),
    setCloseConfirmActive: vi.fn(),
    setInGameIdlePromptActive: vi.fn(),
    setIdleCountdownActive: vi.fn(),
    setIdlePromptOpenedOverMenu: vi.fn(),
    setClosingGame: vi.fn(),
    endPlaytime: vi.fn(),
    setClosedByIdle: vi.fn(),
    bumpLastInput: vi.fn(),
    refetchPlaytimes: vi.fn(),
    clearCloseTimeout: vi.fn(),
    onProgressSaved: vi.fn(),
    onLaunchFailed: vi.fn(),
  };
  const args: UseGameLifecycleArgs = {
    state: makeState(opts.state),
    actions,
    ...spies,
    closedByIdle: vi.fn(() => opts.closedByIdle ?? false),
  };
  return { args, actions, handlers, unlisten, spies };
}

describe('useGameLifecycle', () => {
  beforeEach(() => {
    vi.mocked(listen).mockReset();
    vi.mocked(log.warn).mockReset();
    vi.useFakeTimers();
    vi.setSystemTime(new Date(1_000_000));
    // `gameStartedAt` is monotonic - pin `performance.now()` so the
    // recorded launch instant is deterministic.
    vi.spyOn(performance, 'now').mockReturnValue(1_000_000);
  });

  afterEach(() => {
    vi.restoreAllMocks();
    vi.useRealTimers();
    vi.clearAllMocks();
  });

  it('registers the lifecycle listeners', async () => {
    const bag = makeBag();
    await useGameLifecycle(bag.args);
    expect(bag.handlers.has('game_started')).toBe(true);
    expect(bag.handlers.has('game_stopped')).toBe(true);
    expect(bag.handlers.has('game_restart_failed')).toBe(true);
  });

  it('game_started flips running flags and records the monotonic launch instant', async () => {
    const bag = makeBag();
    await useGameLifecycle(bag.args);

    const launchOption = { label: 'Time trial', type: 'steam', appId: 1 };
    bag.handlers.get('game_started')?.({
      payload: { gameId: 'celeste', restartable: true, option: 2, launchOption },
    });

    expect(bag.actions.setLaunching).toHaveBeenCalledWith(false);
    expect(bag.spies.setRestartable).toHaveBeenCalledWith(true);
    expect(bag.actions.setGameRunning).toHaveBeenCalledWith(true, 'celeste');
    expect(bag.spies.setGameStartedAt).toHaveBeenCalledWith(1_000_000);
    expect(bag.spies.setStartedOption).toHaveBeenCalledWith({ index: 2, option: launchOption });
  });

  it('tells the player that their progress is saved, once the game is closed for good', async () => {
    const bag = makeBag();
    await useGameLifecycle(bag.args);
    const stopped = { gameId: 'celeste', exitCode: 0, progressSaved: true };

    bag.handlers.get('game_stopped')?.({ payload: { ...stopped, restarting: true } });
    expect(bag.spies.onProgressSaved).not.toHaveBeenCalled();
    bag.handlers.get('game_stopped')?.({ payload: { ...stopped, restarting: false } });
    expect(bag.spies.onProgressSaved).toHaveBeenCalledWith('celeste');
  });

  it('game_stopped tears down every session-scoped signal', async () => {
    const bag = makeBag();
    await useGameLifecycle(bag.args);

    bag.handlers.get('game_stopped')?.({ payload: { gameId: 'celeste', exitCode: 0 } });

    expect(bag.actions.setGameRunning).toHaveBeenCalledWith(false, null);
    expect(bag.spies.setRestartable).toHaveBeenCalledWith(false);
    expect(bag.actions.setIngameMenuActive).toHaveBeenCalledWith(false);
    expect(bag.spies.setStartedOption).toHaveBeenCalledWith(null);
    expect(bag.spies.onProgressSaved).not.toHaveBeenCalled();
    expect(bag.spies.setCloseConfirmActive).toHaveBeenCalledWith(false);
    expect(bag.spies.setInGameIdlePromptActive).toHaveBeenCalledWith(false);
    expect(bag.spies.setIdleCountdownActive).toHaveBeenCalledWith(false);
    expect(bag.spies.setIdlePromptOpenedOverMenu).toHaveBeenCalledWith(false);
    expect(bag.spies.clearCloseTimeout).toHaveBeenCalled();
    expect(bag.spies.setClosingGame).toHaveBeenCalledWith(false);
    expect(bag.spies.setGameStartedAt).toHaveBeenCalledWith(0);
    expect(bag.spies.refetchPlaytimes).toHaveBeenCalled();
  });

  it('a game closed for a restart goes to the launching screen, not the carousel', async () => {
    const bag = makeBag({ state: { view: 'playing' } });
    await useGameLifecycle(bag.args);

    bag.handlers.get('game_stopped')?.({
      payload: { gameId: 'celeste', exitCode: null, restarting: true },
    });

    expect(bag.spies.endPlaytime).toHaveBeenCalledWith(true);
    expect(bag.actions.setLaunching).toHaveBeenCalledWith(true);
    expect(bag.actions.setGameRunning).toHaveBeenCalledWith(false, 'celeste');
    expect(bag.actions.setView).not.toHaveBeenCalled();
    expect(bag.spies.setClosingGame).toHaveBeenCalledWith(false);
    expect(bag.spies.clearCloseTimeout).toHaveBeenCalled();
    // Launching first: the carousel shows when neither flag is set.
    const [launching] = vi.mocked(bag.actions.setLaunching).mock.invocationCallOrder;
    const [stopped] = vi.mocked(bag.actions.setGameRunning).mock.invocationCallOrder;
    expect(launching).toBeLessThan(stopped);
  });

  it('a restart that fails is handled like a failed launch', async () => {
    const bag = makeBag();
    await useGameLifecycle(bag.args);

    const error = { kind: 'savesUnavailable', message: 'offline' };
    bag.handlers.get('game_restart_failed')?.({ payload: { gameId: 'celeste', error } });

    expect(bag.actions.setGameRunning).toHaveBeenCalledWith(false);
    expect(bag.spies.onLaunchFailed).toHaveBeenCalledWith(error);
    expect(bag.spies.endPlaytime).toHaveBeenCalledWith(false);
  });

  it('game_stopped returns to the carousel when stopping from the playing view', async () => {
    const bag = makeBag({ state: { view: 'playing' } });
    await useGameLifecycle(bag.args);

    bag.handlers.get('game_stopped')?.({ payload: { gameId: 'celeste', exitCode: 0 } });

    expect(bag.actions.setView).toHaveBeenCalledWith('main');
  });

  it('game_stopped leaves the view alone when not in the playing view', async () => {
    const bag = makeBag({ state: { view: 'settings' } });
    await useGameLifecycle(bag.args);

    bag.handlers.get('game_stopped')?.({ payload: { gameId: 'celeste', exitCode: 0 } });

    expect(bag.actions.setView).not.toHaveBeenCalled();
  });

  it('user-driven stop bumps the idle clock and does not re-arm the slideshow', async () => {
    const bag = makeBag({ closedByIdle: false });
    await useGameLifecycle(bag.args);

    bag.handlers.get('game_stopped')?.({ payload: { gameId: 'celeste', exitCode: 0 } });

    expect(bag.spies.bumpLastInput).toHaveBeenCalled();
    expect(bag.actions.setIdleActive).not.toHaveBeenCalled();
    expect(bag.spies.setClosedByIdle).toHaveBeenCalledWith(false);
  });

  it('idle auto-close re-arms the slideshow immediately and skips the input bump', async () => {
    const bag = makeBag({ closedByIdle: true });
    await useGameLifecycle(bag.args);

    bag.handlers.get('game_stopped')?.({ payload: { gameId: 'celeste', exitCode: 0 } });

    expect(bag.actions.setIdleActive).toHaveBeenCalledWith(true);
    expect(bag.spies.bumpLastInput).not.toHaveBeenCalled();
  });

  it('idle auto-close does not re-arm the slideshow when idle mode is disabled', async () => {
    const bag = makeBag({
      closedByIdle: true,
      state: { uiConfig: makeUiConfig({ idleTimeoutSecs: 0 }) },
    });
    await useGameLifecycle(bag.args);

    bag.handlers.get('game_stopped')?.({ payload: { gameId: 'celeste', exitCode: 0 } });

    expect(bag.actions.setIdleActive).not.toHaveBeenCalled();
  });

  it('idle auto-close does not re-arm the slideshow while locked', async () => {
    const bag = makeBag({ closedByIdle: true, state: { locked: true } });
    await useGameLifecycle(bag.args);

    bag.handlers.get('game_stopped')?.({ payload: { gameId: 'celeste', exitCode: 0 } });

    expect(bag.actions.setIdleActive).not.toHaveBeenCalled();
  });

  // Regression: the idle auto-close path used to check only
  // idleTimeoutSecs / games / locked, so a single-game kiosk whose player
  // walked away mid-game got the whole hidden catalogue on the
  // screensaver. All three slideshow call sites now share
  // `canShowSlideshow`.
  it('idle auto-close does not re-arm the slideshow in only_game mode', async () => {
    const bag = makeBag({ closedByIdle: true, state: { onlyGameId: 'celeste' } });
    await useGameLifecycle(bag.args);

    bag.handlers.get('game_stopped')?.({ payload: { gameId: 'celeste', exitCode: 0 } });

    expect(bag.actions.setIdleActive).not.toHaveBeenCalled();
  });

  it('idle auto-close does not re-arm the slideshow when the locked category has no games', async () => {
    const bag = makeBag({ closedByIdle: true, state: { lockedCategoryId: 'empty' } });
    await useGameLifecycle(bag.args);

    bag.handlers.get('game_stopped')?.({ payload: { gameId: 'celeste', exitCode: 0 } });

    expect(bag.actions.setIdleActive).not.toHaveBeenCalled();
  });

  it('idle auto-close still re-arms when the locked category has games', async () => {
    const bag = makeBag({ closedByIdle: true, state: { lockedCategoryId: 'arcade' } });
    await useGameLifecycle(bag.args);

    bag.handlers.get('game_stopped')?.({ payload: { gameId: 'celeste', exitCode: 0 } });

    expect(bag.actions.setIdleActive).toHaveBeenCalledWith(true);
  });

  it('warns on a non-zero exit code', async () => {
    const bag = makeBag();
    await useGameLifecycle(bag.args);

    bag.handlers.get('game_stopped')?.({ payload: { gameId: 'celeste', exitCode: 137 } });

    expect(log.warn).toHaveBeenCalledWith("Game 'celeste' exited with code 137");
  });

  it('does not warn on a clean (0) or unknown (null) exit code', async () => {
    const bag = makeBag();
    await useGameLifecycle(bag.args);

    bag.handlers.get('game_stopped')?.({ payload: { gameId: 'celeste', exitCode: 0 } });
    bag.handlers.get('game_stopped')?.({ payload: { gameId: 'celeste', exitCode: null } });

    expect(log.warn).not.toHaveBeenCalled();
  });

  it('cleanup unregisters every listener', async () => {
    const bag = makeBag();
    const cleanup = await useGameLifecycle(bag.args);
    cleanup();
    expect(bag.unlisten).toHaveBeenCalledTimes(3);
  });
});
