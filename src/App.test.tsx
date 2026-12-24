// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-36 - App boot + top-level input routing. The orchestrator wires the
// Tauri data fetch, the global keydown handler and every hook together. Here
// the Tauri layer is stubbed so the boot path (loading → main) and the
// keyboard → dispatchAction routing can be asserted in-process. State is read
// back through the DEV-only `window.__APP_STATE__` handle the store exposes.
//
// This file also owns INPUT-70 (idle-slideshow dismissal + the post-dismiss
// input cooldown): both gates live in App.tsx's keyboard and controller
// handlers, which resolve them and return before `dispatchAction` is ever
// called, so this is the only layer where the live implementation runs.

import { cleanup, fireEvent, render, waitFor } from '@solidjs/testing-library';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import App, { preloadImages } from './App';
import { t } from './i18n';
import { logError } from './lib/log';
import { configureUsage, flushUsage } from './lib/usage';
import type { LauncherActions, LauncherState } from './store';
import {
  type Category,
  type ControllerAction,
  type ControllerInputPayload,
  DEFAULT_UI_CONFIG,
  type Game,
  type LaunchOption,
} from './types';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn() }));
// Draws in 3D, which there is no WebGL for here.
vi.mock('./components/EasterEggOverlay', () => ({ default: () => null }));
vi.mock('./lib/log', () => ({
  log: { info: vi.fn(), warn: vi.fn(), error: vi.fn(), debug: vi.fn() },
  logError: vi.fn(),
}));

// Two arcade games (only one with media) plus one in a second category, so
// the idle slideshow has something to show in each category and the
// category-lock scoping is observable. `Image` is stubbed below so the boot
// preload resolves without real network/decode events under happy-dom.
const games: Game[] = [
  {
    id: 'celeste',
    title: 'Celeste',
    developer: 'Maddy',
    players: '1',
    country: ['CA'],
    releaseDate: '2018',
    screenshotUrls: ['game-asset://games/celeste/s1.jpg'],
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
    helpMd: '![Map](help/map.png)\n\n![Other](../hk/cover.png)',
  },
  {
    id: 'pico',
    title: 'Pico Park',
    developer: 'Teco',
    players: '2',
    country: ['JP'],
    releaseDate: '2021',
    screenshotUrls: [],
    launchOptions: [
      {
        label: null,
        description: null,
        imageUrl: null,
        personalSave: false,
        type: 'steam',
        appId: 1,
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
    screenshotUrls: ['game-asset://games/hk/s1.jpg'],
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

const categories: Category[] = [
  { id: 'arcade', label: 'Arcade', gameIds: ['celeste', 'pico'] },
  { id: 'rpg', label: 'RPG', gameIds: ['hk'] },
];

const appState = () =>
  (window as unknown as { __APP_STATE__?: LauncherState }).__APP_STATE__ as LauncherState;
const appActions = () =>
  (window as unknown as { __APP_ACTIONS__?: LauncherActions }).__APP_ACTIONS__ as LauncherActions;

/** Image that reports success on the next microtask - keeps boot fast. */
class InstantImage {
  onload: (() => void) | null = null;
  onerror: (() => void) | null = null;
  set src(_url: string) {
    queueMicrotask(() => this.onload?.());
  }
}

/** Tauri event handlers registered by App and its hooks, by event name. */
let handlers: Map<string, (e: { payload: unknown }) => void>;

/** Fire a controller event through the real `controller_input` listener. */
const pad = (action: ControllerInputPayload['action']) =>
  handlers.get('controller_input')?.({ payload: { action } });

beforeEach(() => {
  vi.stubGlobal('Image', InstantImage);
  handlers = new Map();
  vi.mocked(listen).mockReset();
  vi.mocked(listen).mockImplementation((name, handler) => {
    handlers.set(name as string, handler as unknown as (e: { payload: unknown }) => void);
    return Promise.resolve(vi.fn());
  });
  vi.mocked(invoke).mockReset();
  vi.mocked(invoke).mockImplementation(async (cmd: string) => {
    switch (cmd) {
      case 'get_games':
        return games;
      case 'get_categories':
        return categories;
      case 'get_ui_config':
        return DEFAULT_UI_CONFIG;
      case 'get_playtimes':
        return {};
      case 'get_controller_count':
        return 1;
      case 'get_help_content':
        return '';
      default:
        return undefined;
    }
  });
});

afterEach(() => {
  // `globals: false` disables testing-library's auto-cleanup. Without this a
  // previous test's App keeps its window keydown listener and reacts to the
  // next test's key presses.
  cleanup();
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
  vi.restoreAllMocks();
  vi.clearAllMocks();
});

/** Render and wait until the boot sequence has reached the carousel. */
async function boot() {
  const utils = render(() => <App />);
  await waitFor(() => expect(appState().view).toBe('main'));
  // The controller listener is registered after the data load resolves.
  await waitFor(() => expect(handlers.has('controller_input')).toBe(true));
  return utils;
}

describe('App boot', () => {
  it('shows the loading screen before data resolves', () => {
    const { container } = render(() => <App />);
    // The very first paint is the loading view.
    expect(appState().view).toBe('loading');
    expect(container.textContent).toContain('SideQuest');
  });

  it('boots into the main view with the carousel populated', async () => {
    await boot();
    expect(appState().games).toHaveLength(3);
    expect(appState().categories).toHaveLength(2);
    expect(appState().selectedCategoryId).toBe('arcade');
  });

  it('makes up for a failed first load with the next library change', async () => {
    const answer = vi.mocked(invoke).getMockImplementation();
    let failing = true;
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'get_games' && failing) throw new Error('nope');
      return answer?.(cmd, args);
    });
    render(() => <App />);
    await waitFor(() =>
      expect(logError).toHaveBeenCalledWith('Failed to load launcher data', expect.anything()),
    );
    expect(appState().view).toBe('loading');

    failing = false;
    handlers.get('library_changed')?.({ payload: null });
    await waitFor(() => expect(appState().view).toBe('main'));
    expect(appActions().currentGame()?.id).toBe('celeste');
  });

  it.each([
    ['0', [[{ enabled: false }]]],
    ['1', [[{ enabled: true }]]],
    [null, []],
  ])('brings back the vibration chosen in the settings menu: %s', async (chosen, sent) => {
    if (chosen !== null) localStorage.setItem('vibration', chosen);
    try {
      await boot();
      await waitFor(() => expect(vi.mocked(invoke)).toHaveBeenCalledWith('get_player_state'));
      await new Promise((resolve) => setTimeout(resolve));
      const calls = vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === 'set_vibration_enabled');
      expect(calls.map(([, ...args]) => args)).toEqual(sent);
    } finally {
      localStorage.removeItem('vibration');
    }
  });

  // BOOT-01: one rejected `listen()` used to abort the whole init IIFE -
  // every later registration (including the idle timer) silently never
  // happened and nothing was logged, leaving a launcher that renders but
  // ignores the controller.
  it('logs a failed listener registration and still registers the rest', async () => {
    vi.mocked(listen).mockImplementation((name, handler) => {
      if (name === 'controller_input') return Promise.reject(new Error('ipc down'));
      handlers.set(name as string, handler as unknown as (e: { payload: unknown }) => void);
      return Promise.resolve(vi.fn());
    });

    render(() => <App />);

    await waitFor(() =>
      expect(logError).toHaveBeenCalledWith(
        'Failed to register controller input listener',
        expect.any(Error),
      ),
    );
    // Registrations that come after the failing one still happen.
    await waitFor(() => expect(handlers.has('lock_changed')).toBe(true));
    expect(handlers.has('controller_connected')).toBe(true);
    expect(handlers.has('game_started')).toBe(true);
    // …and the keyboard, registered before it, still routes.
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
    expect(appState().view).toBe('settings');
  });

  // BOOT-02: a media host that accepts the connection and then never
  // answers fires neither `onload` nor `onerror`; without a bound the
  // loading screen outlives the unattended boot.
  it('preloadImages resolves via its timeout when an image never settles', async () => {
    class StalledImage {
      onload: (() => void) | null = null;
      onerror: (() => void) | null = null;
      set src(_url: string) {
        /* never settles */
      }
    }
    vi.stubGlobal('Image', StalledImage);
    vi.useFakeTimers();

    let settled = false;
    void preloadImages(games, 5_000).then(() => {
      settled = true;
    });

    await vi.advanceTimersByTimeAsync(4_000);
    expect(settled).toBe(false);
    await vi.advanceTimersByTimeAsync(1_500);
    expect(settled).toBe(true);

    vi.useRealTimers();
  });

  it('preloadImages resolves as soon as every image settles', async () => {
    await expect(preloadImages(games, 60_000)).resolves.toBeDefined();
  });
});

describe('App keyboard routing', () => {
  it('ArrowRight navigates the carousel to the next game', async () => {
    await boot();
    expect(appState().selectedGameIndex).toBe(0);

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight' }));
    expect(appState().selectedGameIndex).toBe(1);
  });

  it('Escape opens the settings menu', async () => {
    await boot();

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
    expect(appState().view).toBe('settings');
  });

  it('Enter opens the launch picker of a multi-option game and launches the focused option', async () => {
    const versus = {
      ...games[0],
      launchOptions: [
        { ...games[0].launchOptions[0], label: 'Story' },
        { ...games[0].launchOptions[0], label: 'Versus' },
      ],
    };
    const base = vi.mocked(invoke).getMockImplementation();
    vi.mocked(invoke).mockImplementation(async (cmd: string, args?: unknown) => {
      if (cmd === 'get_games') return [versus, ...games.slice(1)];
      if (cmd === 'get_ui_config') return { ...DEFAULT_UI_CONFIG, launchDelaySecs: 0 };
      return base?.(cmd, args as never);
    });
    const { findByRole } = await boot();
    const key = (k: string) => window.dispatchEvent(new KeyboardEvent('keydown', { key: k }));

    key('Enter');
    expect(appState().launchPickerOpen).toBe(true);
    expect(await findByRole('button', { name: 'Versus' })).toBeInTheDocument();
    expect(invoke).not.toHaveBeenCalledWith('launch_game', expect.anything());

    key('ArrowRight');
    key('Enter');
    expect(appState().launchPickerOpen).toBe(false);
    expect(invoke).toHaveBeenCalledWith('launch_game', { id: 'celeste', option: 1, slot: null });
  });

  it('Enter launches a single-option game straight away with option 0', async () => {
    const base = vi.mocked(invoke).getMockImplementation();
    vi.mocked(invoke).mockImplementation(async (cmd: string, args?: unknown) => {
      if (cmd === 'get_ui_config') return { ...DEFAULT_UI_CONFIG, launchDelaySecs: 0 };
      return base?.(cmd, args as never);
    });
    await boot();

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter' }));
    expect(appState().launchPickerOpen).toBe(false);
    expect(invoke).toHaveBeenCalledWith('launch_game', { id: 'celeste', option: 0, slot: null });
  });

  // The platform lists every logged error as an incident.
  it('returns to the carousel from a launch that was called off, without an error', async () => {
    const base = vi.mocked(invoke).getMockImplementation();
    vi.mocked(invoke).mockImplementation(async (cmd: string, args?: unknown) => {
      if (cmd === 'get_ui_config') return { ...DEFAULT_UI_CONFIG, launchDelaySecs: 0 };
      if (cmd === 'launch_game') throw { kind: 'cancelled' };
      return base?.(cmd, args as never);
    });
    await boot();

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter' }));
    expect(appState().launching).toBe(true);
    await waitFor(() => expect(appState().launching).toBe(false));
    expect(appState().view).toBe('main');
    expect(logError).not.toHaveBeenCalled();
  });
});

// The countdown went on underneath the lock screen and started the game.
it('calls off the countdown of a launch when the station is locked', async () => {
  const base = vi.mocked(invoke).getMockImplementation();
  vi.mocked(invoke).mockImplementation(async (cmd: string, args?: unknown) => {
    if (cmd === 'get_ui_config') return { ...DEFAULT_UI_CONFIG, launchDelaySecs: 0.3 };
    return base?.(cmd, args as never);
  });
  await boot();
  await waitFor(() => expect(handlers.has('lock_changed')).toBe(true));

  window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter' }));
  expect(appState().launchingGame?.id).toBe('celeste');
  handlers.get('lock_changed')?.({ payload: { locked: true } });
  await new Promise((resolve) => setTimeout(resolve, 600));

  expect(appState().launchingGame).toBeNull();
  expect(invoke).toHaveBeenCalledWith('cancel_pre_launching');
  expect(invoke).not.toHaveBeenCalledWith('launch_game', expect.anything());
});

// A Home Assistant automation on "station is online" sends these while the
// artwork is still loading.
it('hears of a lock, the restrictions and a running game from before it was listening', async () => {
  const base = vi.mocked(invoke).getMockImplementation();
  vi.mocked(invoke).mockImplementation(async (cmd: string, args?: unknown) => {
    if (cmd !== 'page_ready') return base?.(cmd, args as never);
    // The backend sends the events once more.
    handlers.get('game_started')?.({ payload: { gameId: 'hk', restartable: true } });
    handlers.get('lock_changed')?.({ payload: { locked: true } });
    handlers.get('only_game_changed')?.({ payload: { onlyGameId: 'hk' } });
    handlers.get('locked_category_changed')?.({ payload: { lockedCategoryId: 'rpg' } });
  });
  await boot();

  await waitFor(() => expect(appState().locked).toBe(true));
  expect(appState().onlyGameId).toBe('hk');
  expect(appState().lockedCategoryId).toBe('rpg');
  expect(appState().selectedCategoryId).toBe('rpg');
  expect(appState().runningGameId).toBe('hk');
  expect(appState().view).toBe('playing');
});

// ── INPUT-70 idle gate (keyboard + controller, on the live path) ────────────

describe('idle slideshow dismissal (INPUT-70)', () => {
  beforeEach(() => {
    // Deterministic shuffle inside IdleOverlay: with Math.random pinned to
    // 0 the eligible list is reversed, so the first slide is the LAST
    // eligible game.
    vi.spyOn(Math, 'random').mockReturnValue(0);
  });

  it('any key dismisses the slideshow and selects the game on screen', async () => {
    await boot();
    appActions().setIdleActive(true);
    await waitFor(() => expect(appState().idleActive).toBe(true));

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight' }));

    expect(appState().idleActive).toBe(false);
    // First slide is 'hk' (rpg) - dismissing hands the user that game.
    expect(appState().selectedCategoryId).toBe('rpg');
  });

  it('any controller input dismisses the slideshow', async () => {
    await boot();
    appActions().setIdleActive(true);
    await waitFor(() => expect(appState().idleActive).toBe(true));

    pad('a');

    expect(appState().idleActive).toBe(false);
    expect(appState().selectedCategoryId).toBe('rpg');
  });

  it('input inside the post-dismiss cooldown is swallowed, and works after it', async () => {
    await boot();
    appActions().setIdleActive(true);
    await waitFor(() => expect(appState().idleActive).toBe(true));

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight' }));
    expect(appState().view).toBe('main');

    // Immediately after the wake press: swallowed, on both input sources.
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
    pad('home');
    expect(appState().view).toBe('main');

    // Step the monotonic clock past the 500 ms cooldown. `performance.now()`
    // and not `Date.now()`: a wall-clock step backwards here used to make
    // the elapsed calculation negative and swallow input for its duration.
    vi.spyOn(performance, 'now').mockReturnValue(performance.now() + 5_000);

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
    expect(appState().view).toBe('settings');
  });

  // Regression: the slideshow used to be handed `state.games` unscoped, so
  // an operator-locked cabinet leaked every category into the screensaver -
  // and dismissing such a slide selected the out-of-category game.
  it('is scoped to the locked category', async () => {
    const { queryByRole } = await boot();
    appActions().setLockedCategoryId('arcade');
    appActions().setIdleActive(true);
    await waitFor(() => expect(appState().idleActive).toBe(true));

    // Only the arcade game with screenshots is eligible.
    expect(queryByRole('heading', { name: 'Celeste' })).toBeInTheDocument();
    expect(queryByRole('heading', { name: 'Hollow Knight' })).toBeNull();

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight' }));

    expect(appState().selectedCategoryId).toBe('arcade');
  });
});

describe('heartbeat', () => {
  it('tells the backend what is on screen as soon as it changes', async () => {
    await boot();
    const activities = () =>
      vi
        .mocked(invoke)
        .mock.calls.filter(([cmd]) => cmd === 'ui_heartbeat')
        .map(([, args]) => (args as { activity: string }).activity);
    expect(activities()[0]).toBe('loading: no game');
    expect(activities().slice(-1)[0]).toMatch(/^main: celeste/);

    appActions().setIdleActive(true);
    await waitFor(() => expect(activities().slice(-1)[0]).toMatch(/^slideshow: \w+ \(s1\.jpg\)$/));
  });
});

describe('per-game help', () => {
  it("resolves help.md images inside the running game's package only", async () => {
    const { getByRole, getByAltText } = await boot();
    // After boot: the store only publishes `__APP_STATE__` in DEV.
    vi.stubEnv('DEV', false);
    await waitFor(() => expect(handlers.has('game_started')).toBe(true));
    handlers.get('game_started')?.({ payload: { gameId: 'celeste' } });
    await waitFor(() => expect(appState().view).toBe('playing'));
    pad('home');
    await waitFor(() => expect(appState().ingameMenuActive).toBe(true));
    fireEvent.click(getByRole('button', { name: t('menu.help') }));

    await waitFor(() =>
      expect(getByAltText('Map')).toHaveAttribute('src', 'game-asset://games/celeste/help/map.png'),
    );
    expect(getByAltText('Other')).not.toHaveAttribute('src');
  });
});

describe('a library change during the launch countdown', () => {
  const [single] = games;
  const options = ['versus', 'coop'].map((label) => ({ ...single.launchOptions[0], label }));
  const story = { ...options[0], label: 'story' };
  /** `celeste` with these launch options, or without it. */
  const library = (launchOptions: LaunchOption[] | null) => [
    ...(launchOptions ? [{ ...single, launchOptions }] : []),
    ...games.slice(1),
  ];

  /** Boot, then have the library change to `changed` with pictures that take `images` to load. */
  async function change(changed: Game[], images: Promise<void>, during: () => void = () => {}) {
    let current = library(options);
    const answer = vi.mocked(invoke).getMockImplementation();
    vi.mocked(invoke).mockImplementation(async (cmd, args) =>
      cmd === 'get_games' ? current : answer?.(cmd, args),
    );
    await boot();
    appActions().setUiConfig({ ...DEFAULT_UI_CONFIG, launchDelaySecs: 60 });
    vi.stubGlobal(
      'Image',
      class {
        onload: (() => void) | null = null;
        set src(_url: string) {
          void images.then(() => this.onload?.());
        }
      },
    );
    current = changed;
    during();
    vi.mocked(invoke).mockClear();
    handlers.get('library_changed')?.({ payload: null });
    await waitFor(() => expect(vi.mocked(invoke)).toHaveBeenCalledWith('get_categories'));
  }
  const countDown = () => appActions().setLaunchingGame(appState().games[0], 1);

  it.each([
    ['an option was put before it', library([story, ...options])],
    ['the game is gone', library(null)],
  ])('cancels it before the new pictures are there: %s', async (_, changed) => {
    await change(changed, new Promise(() => {}), countDown);
    await waitFor(() => expect(appState().launchingGame).toBeNull());
    expect(vi.mocked(invoke)).toHaveBeenCalledWith('cancel_pre_launching');
  });

  it('cancels one that began while the new pictures were loading', async () => {
    let loaded = () => {};
    const images = new Promise<void>((resolve) => {
      loaded = resolve;
    });
    await change(library([story, ...options]), images);
    countDown();
    loaded();
    await waitFor(() => expect(appState().games[0].launchOptions).toHaveLength(3));
    expect(appState().launchingGame).toBeNull();
    expect(vi.mocked(invoke)).toHaveBeenCalledWith('cancel_pre_launching');
  });

  it('leaves it alone when the launch options stay as they were', async () => {
    const [celeste, ...others] = library(options);
    const changed = [{ ...celeste, title: 'Celeste 2' }, ...others];
    await change(changed, Promise.resolve(), countDown);
    await waitFor(() => expect(appState().games[0].title).toBe('Celeste 2'));
    expect(appState().launchingGame?.id).toBe('celeste');
    expect(vi.mocked(invoke)).not.toHaveBeenCalledWith('cancel_pre_launching');
  });
});

describe('a game started over MQTT', () => {
  const start = async (prepare: () => void) => {
    const app = await boot();
    vi.stubEnv('DEV', false);
    await waitFor(() => expect(handlers.has('game_started')).toBe(true));
    prepare();
    handlers.get('game_started')?.({ payload: { gameId: 'celeste', restartable: false } });
    return app;
  };

  it('ends the slideshow, so that the first Guide press counts', async () => {
    await start(() => appActions().setIdleActive(true));
    expect(appState().idleActive).toBe(false);
    pad('home');
    expect(appState().ingameMenuActive).toBe(true);
  });

  it('ends the countdown of another game', async () => {
    await start(() => appActions().setLaunchingGame(appState().games[1]));
    expect(appState().launchingGame).toBeNull();
    pad('home');
    expect(appState().ingameMenuActive).toBe(true);
  });

  it.each(['media', 'settings', 'easter-egg'] as const)(
    'closes the %s view, so that Guide opens a menu that works',
    async (view) => {
      const { getByRole } = await start(() => appActions().setView(view));
      expect(appState().view).toBe('playing');

      pad('home');
      expect(getByRole('button', { name: t('playing.resumeGame') })).toBeInTheDocument();
      vi.mocked(invoke).mockClear();
      pad('a');
      expect(vi.mocked(invoke)).toHaveBeenCalledWith('close_ingame_menu', { leaveGame: false });
    },
  );
});

describe('the easter egg', () => {
  const found = () =>
    vi.mocked(invoke).mock.calls.filter(([command]) => command === 'easter_egg_found').length;
  const arrows = ['Up', 'Up', 'Down', 'Down', 'Left', 'Right', 'Left', 'Right'];

  it('is reported when a player enters its code on the controller', async () => {
    await boot();
    const directions = arrows.map((a) => `nav_${a.toLowerCase()}` as ControllerAction);
    for (const action of [...directions, 'b'] as const) pad(action);
    expect(found()).toBe(0);
    pad('a');
    expect(appState().view).toBe('easter-egg');
    expect(found()).toBe(1);
  });

  it('is reported when a player enters its code on the keyboard', async () => {
    await boot();
    for (const key of [...arrows.map((a) => `Arrow${a}`), 'b', 'a'])
      fireEvent.keyDown(window, { key });
    expect(appState().view).toBe('easter-egg');
    expect(found()).toBe(1);
  });

  it('is not when an admin opens it from elsewhere', async () => {
    await boot();
    await waitFor(() => expect(handlers.has('easter_egg_triggered')).toBe(true));
    handlers.get('easter_egg_triggered')?.({ payload: null });
    expect(appState().view).toBe('easter-egg');
    expect(found()).toBe(0);
  });
});

// The game has these presses too: a menu they opened behind it was closed by the
// next press of Guide, which was meant to open it.
it('leaves Start to the running game, where one press of Guide opens the menu', async () => {
  await boot();
  await waitFor(() => expect(handlers.has('game_restart_failed')).toBe(true));
  handlers.get('game_started')?.({ payload: { gameId: 'celeste', restartable: false } });
  await waitFor(() => expect(appState().view).toBe('playing'));

  pad('start');
  expect(appState().ingameMenuActive).toBe(false);
  pad('home');
  expect(appState().ingameMenuActive).toBe(true);
  pad('start');
  expect(appState().ingameMenuActive).toBe(true);
});

describe('restarting a game from the in-game menu', () => {
  const start = async (restartable: boolean) => {
    const app = await boot();
    vi.stubEnv('DEV', false);
    await waitFor(() => expect(handlers.has('game_restart_failed')).toBe(true));
    handlers.get('game_started')?.({ payload: { gameId: 'celeste', restartable } });
    await waitFor(() => expect(appState().view).toBe('playing'));
    pad('home');
    await waitFor(() => expect(appState().ingameMenuActive).toBe(true));
    return app;
  };

  /** Picks Restart game in the menu, then the dialog's left button. */
  const confirmRestart = () => {
    pad('nav_down');
    pad('a');
    pad('nav_left');
    pad('a');
  };

  it('asks first, with Cancel pre-selected, and Cancel leads back to the menu', async () => {
    const { getByText, queryByText } = await start(true);
    vi.mocked(invoke).mockClear();
    pad('nav_down');
    pad('a');
    expect(getByText(t('playing.restartTitle'))).toBeInTheDocument();
    pad('a');
    expect(queryByText(t('playing.restartTitle'))).toBeNull();
    expect(appState().ingameMenuActive).toBe(true);
    expect(vi.mocked(invoke)).not.toHaveBeenCalledWith('restart_game');
  });

  it('Close Game still closes for good after a cancelled restart', async () => {
    const { getByText } = await start(true);
    vi.mocked(invoke).mockClear();
    pad('nav_down');
    pad('a');
    pad('b');
    pad('nav_up');
    pad('nav_up');
    pad('a');
    expect(getByText(t('playing.exitTitle'))).toBeInTheDocument();
    pad('nav_left');
    pad('a');
    expect(vi.mocked(invoke)).toHaveBeenCalledWith('close_ingame_menu', { leaveGame: true });
    expect(vi.mocked(invoke)).not.toHaveBeenCalledWith('restart_game');
  });

  it('closes the game, stays on the launching screen and comes back to the game', async () => {
    const { getByText } = await start(true);
    confirmRestart();
    await waitFor(() => expect(vi.mocked(invoke)).toHaveBeenCalledWith('restart_game'));
    expect(getByText(t('game.closing', { title: 'Celeste' }))).toBeInTheDocument();

    handlers.get('game_stopped')?.({
      payload: { gameId: 'celeste', exitCode: null, restarting: true },
    });
    expect(getByText(t('game.launching', { title: 'Celeste' }))).toBeInTheDocument();
    expect(appState().view).toBe('playing');

    handlers.get('game_started')?.({ payload: { gameId: 'celeste', restartable: true } });
    expect(appState().gameRunning).toBe(true);
    expect(appState().launching).toBe(false);
    expect(appState().ingameMenuActive).toBe(false);
  });

  it('returns to the carousel when the game does not start again', async () => {
    await start(true);
    confirmRestart();
    handlers.get('game_stopped')?.({
      payload: { gameId: 'celeste', exitCode: null, restarting: true },
    });
    handlers.get('game_restart_failed')?.({
      payload: { gameId: 'celeste', error: { kind: 'savesUnavailable', message: 'offline' } },
    });
    expect(appState().view).toBe('main');
    expect(appState().launching).toBe(false);
    expect(appState().runningGameId).toBeNull();
  });

  it('is not offered for any other launch option', async () => {
    const { queryByRole } = await start(false);
    expect(queryByRole('button', { name: t('playing.restartGame') })).toBeNull();
  });
});

describe('usage counters', () => {
  let counted: string[];
  const flushed = async () => {
    // The dialogs know how they were answered a moment after they close.
    await Promise.resolve();
    flushUsage();
    return counted;
  };
  beforeEach(() => {
    counted = [];
    configureUsage((counts) => {
      for (const c of counts) counted.push(c.dim ? `${c.kind}:${c.dim}` : c.kind);
    });
  });
  afterEach(() => configureUsage(null));

  it('counts a visit, the inputs it used, a category switch and a launch', async () => {
    const base = vi.mocked(invoke).getMockImplementation();
    vi.mocked(invoke).mockImplementation(async (cmd: string, args?: unknown) => {
      if (cmd === 'get_ui_config') return { ...DEFAULT_UI_CONFIG, launchDelaySecs: 0 };
      return base?.(cmd, args as never);
    });
    await boot();
    expect(await flushed()).toEqual([]);

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight' }));
    pad('rb');
    expect(appActions().currentGame()?.id).toBe('hk');
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter' }));
    expect(invoke).toHaveBeenCalledWith('launch_game', { id: 'hk', option: 0, slot: null });
    expect(await flushed()).toEqual([
      'visit',
      'input_used:keyboard',
      'input_used:gamepad',
      'category_open:rpg',
      'game_view:hk',
      'game_launch:hk',
    ]);
    // Nothing of it names anybody, and none of it reaches the backend's other commands.
    expect(invoke).not.toHaveBeenCalledWith('usage_count', expect.anything());
  });

  it('counts a game that was only looked at, once it stayed selected for a while', async () => {
    await boot();
    vi.useFakeTimers();
    try {
      window.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight' }));
      vi.advanceTimersByTime(1000);
      window.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowLeft' }));
      vi.advanceTimersByTime(5000);
      vi.advanceTimersByTime(5000);
      expect(await flushed()).toEqual(['visit', 'input_used:keyboard', 'game_view:celeste']);
    } finally {
      vi.useRealTimers();
    }
  });

  it('counts how "Restart game?" and "Exit game?" were answered', async () => {
    await boot();
    vi.stubEnv('DEV', false);
    await waitFor(() => expect(handlers.has('game_restart_failed')).toBe(true));
    handlers.get('game_started')?.({ payload: { gameId: 'celeste', restartable: true } });
    await waitFor(() => expect(appState().view).toBe('playing'));
    pad('home');
    await waitFor(() => expect(appState().ingameMenuActive).toBe(true));
    // Restart game → Cancel, which is pre-selected.
    pad('nav_down');
    pad('a');
    pad('a');
    await Promise.resolve();
    // Exit game → Close game.
    pad('nav_up');
    pad('nav_up');
    pad('a');
    pad('nav_left');
    pad('a');
    expect(await flushed()).toEqual([
      'visit',
      'input_used:gamepad',
      'ingame_menu:opened',
      'ingame_menu:restart',
      'restart_dialog:shown',
      'restart_dialog:cancelled',
      'ingame_menu:exit',
      'exit_dialog:shown',
      'exit_dialog:confirmed',
    ]);
  });
});
