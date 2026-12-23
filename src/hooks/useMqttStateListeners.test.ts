// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-15 - `useMqttStateListeners` event fan-out. Mirrors the Rust MQTT
// thread's `lock_changed` / `only_game_changed` / `locked_category_changed` /
// `easter_egg_triggered` / `slideshow_triggered` events into store actions.
// The slideshow branch repeats the idle-timer's disable matrix, so each guard
// gets its own case here.

import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { logError } from '../lib/log';
import type { LauncherActions, LauncherState } from '../store';
import { DEFAULT_PLAYER_STATE, DEFAULT_UI_CONFIG } from '../types';
import { useMqttStateListeners } from './useMqttStateListeners';

vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn() }));
vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
vi.mock('../lib/log', () => ({
  log: { info: vi.fn(), warn: vi.fn(), error: vi.fn(), debug: vi.fn() },
  logError: vi.fn(),
}));

const flush = () => new Promise<void>((r) => setTimeout(r, 0));

const makeState = (overrides: Partial<LauncherState> = {}): LauncherState => ({
  view: 'main',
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
  gameRunning: false,
  runningGameId: null,
  locked: false,
  onlyGameId: null,
  lockedCategoryId: null,
  uiConfig: DEFAULT_UI_CONFIG,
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

function wireListen() {
  const handlers = new Map<string, Handler>();
  const unlisten = vi.fn();
  vi.mocked(listen).mockImplementation((name, handler) => {
    handlers.set(name as string, handler as unknown as Handler);
    return Promise.resolve(unlisten);
  });
  return { handlers, unlisten };
}

describe('useMqttStateListeners', () => {
  beforeEach(() => {
    vi.mocked(listen).mockReset();
    vi.mocked(invoke).mockReset();
    vi.mocked(invoke).mockResolvedValue(undefined);
    vi.mocked(logError).mockReset();
  });

  afterEach(() => vi.clearAllMocks());

  it('registers all five MQTT-driven listeners', async () => {
    const { handlers } = wireListen();
    await useMqttStateListeners({ state: makeState(), actions: makeActions() });
    for (const name of [
      'lock_changed',
      'only_game_changed',
      'locked_category_changed',
      'easter_egg_triggered',
      'slideshow_triggered',
    ]) {
      expect(handlers.has(name)).toBe(true);
    }
  });

  it('lock_changed sets the flag and forwards apply_lock to the backend', async () => {
    const { handlers } = wireListen();
    const actions = makeActions();
    await useMqttStateListeners({ state: makeState(), actions });

    handlers.get('lock_changed')?.({ payload: { locked: true } });

    expect(actions.setLocked).toHaveBeenCalledWith(true);
    expect(invoke).toHaveBeenCalledWith('apply_lock', { locked: true });
  });

  it('lock_changed logs a failed apply_lock without throwing', async () => {
    const { handlers } = wireListen();
    vi.mocked(invoke).mockRejectedValue(new Error('boom'));
    await useMqttStateListeners({ state: makeState(), actions: makeActions() });

    handlers.get('lock_changed')?.({ payload: { locked: false } });
    await flush();

    expect(logError).toHaveBeenCalledWith('apply_lock failed', expect.any(Error));
  });

  it('only_game_changed pins the carousel to index 0 when an id is set', async () => {
    const { handlers } = wireListen();
    const actions = makeActions();
    await useMqttStateListeners({ state: makeState(), actions });

    handlers.get('only_game_changed')?.({ payload: { onlyGameId: 'celeste' } });

    expect(actions.setOnlyGameId).toHaveBeenCalledWith('celeste');
    expect(actions.setSelectedGameIndex).toHaveBeenCalledWith(0);
  });

  it('only_game_changed clearing the id does not reset the index', async () => {
    const { handlers } = wireListen();
    const actions = makeActions();
    await useMqttStateListeners({ state: makeState(), actions });

    handlers.get('only_game_changed')?.({ payload: { onlyGameId: null } });

    expect(actions.setOnlyGameId).toHaveBeenCalledWith(null);
    expect(actions.setSelectedGameIndex).not.toHaveBeenCalled();
  });

  it('locked_category_changed forwards the id', async () => {
    const { handlers } = wireListen();
    const actions = makeActions();
    await useMqttStateListeners({ state: makeState(), actions });

    handlers.get('locked_category_changed')?.({ payload: { lockedCategoryId: 'rpg' } });

    expect(actions.setLockedCategoryId).toHaveBeenCalledWith('rpg');
  });

  it('easter_egg_triggered switches to the easter-egg view', async () => {
    const { handlers } = wireListen();
    const actions = makeActions();
    await useMqttStateListeners({ state: makeState(), actions });

    handlers.get('easter_egg_triggered')?.({ payload: {} });

    expect(actions.setView).toHaveBeenCalledWith('easter-egg');
  });

  it.each([
    ['locked launcher', { locked: true }],
    ['a game is running', { gameRunning: true }],
    ['a game is launching', { launching: true }],
    ['the countdown to a launch', { launchingGame: makeState().games[0] }],
  ])('easter_egg_triggered is ignored: %s', async (_label, overrides) => {
    const { handlers } = wireListen();
    const actions = makeActions();
    await useMqttStateListeners({ state: makeState(overrides), actions });

    handlers.get('easter_egg_triggered')?.({ payload: {} });

    expect(actions.setView).not.toHaveBeenCalled();
  });

  it('slideshow_triggered activates the slideshow on a clean main view', async () => {
    const { handlers } = wireListen();
    const actions = makeActions();
    await useMqttStateListeners({ state: makeState(), actions });

    handlers.get('slideshow_triggered')?.({ payload: {} });

    expect(actions.setIdleActive).toHaveBeenCalledWith(true);
  });

  it.each(['settings', 'easter-egg', 'account', 'media'] as const)(
    'slideshow_triggered closes the %s view before activating',
    async (view) => {
      const { handlers } = wireListen();
      const actions = makeActions();
      await useMqttStateListeners({ state: makeState({ view }), actions });

      handlers.get('slideshow_triggered')?.({ payload: {} });

      expect(actions.setView).toHaveBeenCalledWith('main');
      expect(actions.setIdleActive).toHaveBeenCalledWith(true);
    },
  );

  it.each([
    ['locked launcher', { locked: true }],
    ['only-game mode', { onlyGameId: 'celeste' }],
    ['no games configured', { games: [] }],
    ['locked category with no games', { lockedCategoryId: 'empty' }],
    ['slideshow already up', { idleActive: true }],
    ['a game is running', { gameRunning: true }],
    ['a game is launching', { launching: true }],
    ['the countdown to a launch', { launchingGame: makeState().games[0] }],
  ])('slideshow_triggered is suppressed: %s', async (_label, overrides) => {
    const { handlers } = wireListen();
    const actions = makeActions();
    await useMqttStateListeners({
      state: makeState(overrides as Partial<LauncherState>),
      actions,
    });

    handlers.get('slideshow_triggered')?.({ payload: {} });

    expect(actions.setIdleActive).not.toHaveBeenCalled();
  });

  it('cleanup unregisters every listener', async () => {
    const { unlisten } = wireListen();
    const cleanup = await useMqttStateListeners({ state: makeState(), actions: makeActions() });
    cleanup();
    expect(unlisten).toHaveBeenCalledTimes(5);
  });
});
