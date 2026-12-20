// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-14 - `useControllerCount` listener wiring. The hook registers the
// `controller_connected` / `controller_disconnected` Tauri events as +1 / -1
// adjustments and primes the count once via `get_controller_count`. The
// listeners and the priming invoke are stubbed so the test can drive each
// branch deterministically.

import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { logError } from '../lib/log';
import type { LauncherActions } from '../store';
import { useControllerCount } from './useControllerCount';

vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn() }));
vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
vi.mock('../lib/log', () => ({
  log: { info: vi.fn(), warn: vi.fn(), error: vi.fn(), debug: vi.fn() },
  logError: vi.fn(),
}));

const flush = () => new Promise<void>((r) => setTimeout(r, 0));

// Minimal stub - the hook only ever touches the three count actions, but the
// store contract demands the full surface.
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

interface Wired {
  handlers: Map<string, (e: { payload: unknown }) => void>;
  unlisten: ReturnType<typeof vi.fn>;
}

function wireListen(): Wired {
  const handlers = new Map<string, (e: { payload: unknown }) => void>();
  const unlisten = vi.fn();
  vi.mocked(listen).mockImplementation((name, handler) => {
    handlers.set(name as string, handler as unknown as (e: { payload: unknown }) => void);
    return Promise.resolve(unlisten);
  });
  return { handlers, unlisten };
}

describe('useControllerCount', () => {
  beforeEach(() => {
    vi.mocked(listen).mockReset();
    vi.mocked(invoke).mockReset();
    vi.mocked(logError).mockReset();
  });

  afterEach(() => {
    vi.clearAllMocks();
  });

  it('registers both connection listeners', async () => {
    const { handlers } = wireListen();
    vi.mocked(invoke).mockResolvedValue(0);
    const actions = makeActions();

    await useControllerCount({ actions });

    expect(handlers.has('controller_connected')).toBe(true);
    expect(handlers.has('controller_disconnected')).toBe(true);
  });

  it('connected event bumps the count by +1', async () => {
    const { handlers } = wireListen();
    vi.mocked(invoke).mockResolvedValue(0);
    const actions = makeActions();

    await useControllerCount({ actions });
    handlers.get('controller_connected')?.({ payload: {} });

    expect(actions.adjustControllerCount).toHaveBeenCalledWith(1);
  });

  it('disconnected event drops the count by -1', async () => {
    const { handlers } = wireListen();
    vi.mocked(invoke).mockResolvedValue(0);
    const actions = makeActions();

    await useControllerCount({ actions });
    handlers.get('controller_disconnected')?.({ payload: {} });

    expect(actions.adjustControllerCount).toHaveBeenCalledWith(-1);
  });

  it('primes the count from get_controller_count', async () => {
    wireListen();
    vi.mocked(invoke).mockResolvedValue(3);
    const actions = makeActions();

    await useControllerCount({ actions });
    await flush();

    expect(invoke).toHaveBeenCalledWith('get_controller_count');
    expect(actions.setControllerCount).toHaveBeenCalledWith(3);
  });

  it('logs (and swallows) a failed priming invoke without touching the count', async () => {
    wireListen();
    vi.mocked(invoke).mockRejectedValue(new Error('no backend'));
    const actions = makeActions();

    await useControllerCount({ actions });
    await flush();

    expect(actions.setControllerCount).not.toHaveBeenCalled();
    expect(logError).toHaveBeenCalledWith('get_controller_count failed', expect.any(Error));
  });

  it('cleanup unregisters both listeners', async () => {
    const { unlisten } = wireListen();
    vi.mocked(invoke).mockResolvedValue(0);
    const actions = makeActions();

    const cleanup = await useControllerCount({ actions });
    cleanup();

    expect(unlisten).toHaveBeenCalledTimes(2);
  });
});
