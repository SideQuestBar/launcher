// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-17 - `usePlaytime` live session/total memos. Drives a 1 Hz monotonic
// ticker that only runs while a game is unlocked-and-running, and subtracts
// time spent locked (game paused via SIGSTOP) from the displayed totals.

import { createRoot, createSignal } from 'solid-js';
import { createStore } from 'solid-js/store';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { LauncherState } from '../store';
import { DEFAULT_PLAYER_STATE, DEFAULT_UI_CONFIG, type Game } from '../types';
import { usePlaytime } from './usePlaytime';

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

const baseState = (overrides: Partial<LauncherState> = {}): LauncherState => ({
  view: 'playing',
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

const T0 = 1_000_000;
const flush = () => Promise.resolve();

interface Harness {
  result: ReturnType<typeof usePlaytime>;
  setState: ReturnType<typeof createStore<LauncherState>>[1];
  setGameStartedAt: (n: number) => void;
  setRunningGame: (g: Game | null) => void;
  dispose: () => void;
}

function mount(initial: Partial<LauncherState> = {}, startedAt = T0): Harness {
  let harness!: Harness;
  createRoot((dispose) => {
    const [state, setState] = createStore<LauncherState>(baseState(initial));
    const [gameStartedAt, setGameStartedAt] = createSignal(startedAt);
    const [runningGame, setRunningGame] = createSignal<Game | null>(
      initial.gameRunning ? makeGame() : null,
    );
    const result = usePlaytime({ state, gameStartedAt, runningGame });
    harness = { result, setState, setGameStartedAt, setRunningGame, dispose };
  });
  return harness;
}

describe('usePlaytime', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date(T0));
    // The hook measures against `performance.now()` (monotonic), which the
    // fake clock starts at 0 - advance it so it agrees with `T0`, the
    // `gameStartedAt` instant the harness feeds in.
    vi.advanceTimersByTime(T0);
  });

  afterEach(() => {
    vi.useRealTimers();
    vi.clearAllMocks();
  });

  it('reports zero session time when no game is running', () => {
    const h = mount({ gameRunning: false });
    expect(h.result.sessionPlaytimeSecs()).toBe(0);
    h.dispose();
  });

  it('reports zero session time when the start instant is unset', () => {
    const h = mount({ gameRunning: true }, 0);
    expect(h.result.sessionPlaytimeSecs()).toBe(0);
    h.dispose();
  });

  it('counts elapsed seconds while a game runs', async () => {
    const h = mount({ gameRunning: true }, T0);
    await flush(); // let the ticker effect arm
    vi.advanceTimersByTime(5_000); // 5 ticks, clock now T0+5s
    expect(h.result.sessionPlaytimeSecs()).toBe(5);
    h.dispose();
  });

  it('freezes the session clock while locked and resumes after unlock', async () => {
    const h = mount({ gameRunning: true }, T0);
    await flush();
    vi.advanceTimersByTime(4_000); // played 4s
    expect(h.result.sessionPlaytimeSecs()).toBe(4);

    h.setState('locked', true);
    await flush();
    vi.advanceTimersByTime(10_000); // 10s locked - must not count

    expect(h.result.sessionPlaytimeSecs()).toBe(4);

    h.setState('locked', false);
    await flush();
    vi.advanceTimersByTime(3_000); // 3 more seconds of real play

    expect(h.result.sessionPlaytimeSecs()).toBe(7);
    h.dispose();
  });

  it('a restarted game goes on with its session, an ended one does not', async () => {
    const h = mount({ gameRunning: true, playtimes: { celeste: 100 } }, T0);
    await flush();
    vi.advanceTimersByTime(5_000);

    const stop = (restarting: boolean) => {
      h.result.endPlaytime(restarting);
      h.setState('gameRunning', false);
      h.setGameStartedAt(0);
    };
    const start = async () => {
      h.setGameStartedAt(performance.now());
      h.setState('gameRunning', true);
      await flush();
    };
    stop(true);
    h.setState('playtimes', { celeste: 105 });
    expect(h.result.sessionPlaytimeSecs()).toBe(0);
    vi.advanceTimersByTime(3_000); // closing and launching: not play time
    await start();
    vi.advanceTimersByTime(2_000);
    expect(h.result.sessionPlaytimeSecs()).toBe(7);
    expect(h.result.totalPlaytimeSecs()).toBe(107);

    stop(false);
    await start();
    vi.advanceTimersByTime(2_000);
    expect(h.result.sessionPlaytimeSecs()).toBe(2);
    h.dispose();
  });

  it('total = persisted lifetime + live session for the running game', async () => {
    const h = mount({ gameRunning: true, playtimes: { celeste: 100 } }, T0);
    await flush();
    vi.advanceTimersByTime(5_000);
    expect(h.result.totalPlaytimeSecs()).toBe(105);
    h.dispose();
  });

  it('total falls back to launchingGame before the game reports as running', () => {
    const h = mount(
      { gameRunning: false, launchingGame: makeGame(), playtimes: { celeste: 42 } },
      0,
    );
    // No live session yet (gameRunning false), so just the persisted total.
    expect(h.result.totalPlaytimeSecs()).toBe(42);
    h.dispose();
  });

  it('total is zero when there is neither a running nor a launching game', () => {
    const h = mount({ gameRunning: false, launchingGame: null });
    expect(h.result.totalPlaytimeSecs()).toBe(0);
    h.dispose();
  });
});
