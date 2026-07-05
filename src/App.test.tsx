// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-36 - App boot + top-level input routing. The orchestrator wires the
// Tauri data fetch, the global keydown handler and every hook together. Here
// the Tauri layer is stubbed so the boot path (loading → main) and the
// keyboard → dispatchAction routing can be asserted in-process. State is read
// back through the DEV-only `window.__APP_STATE__` handle the store exposes.

import { render, waitFor } from '@solidjs/testing-library';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import App from './App';
import type { LauncherState } from './store';
import { type Category, DEFAULT_UI_CONFIG, type Game } from './types';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn() }));
vi.mock('./lib/log', () => ({
  log: { info: vi.fn(), warn: vi.fn(), error: vi.fn(), debug: vi.fn() },
  logError: vi.fn(),
}));

// Two games in the same category, NO media urls - so preloadImages resolves
// immediately (empty url list) and the boot path doesn't depend on image
// load events firing under happy-dom.
const games: Game[] = [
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
    id: 'pico',
    title: 'Pico Park',
    developer: 'Teco',
    players: '2',
    country: 'JP',
    releaseDate: '2021',
    categoryId: 'arcade',
    screenshotUrls: [],
    launcher: { type: 'steam', appId: 1 },
    description: ['x'],
  },
];

const categories: Category[] = [{ id: 'arcade', label: 'Arcade', sortOrder: 0 }];

const appState = () =>
  (window as unknown as { __APP_STATE__?: LauncherState }).__APP_STATE__ as LauncherState;

beforeEach(() => {
  vi.mocked(listen).mockReset();
  vi.mocked(listen).mockResolvedValue(vi.fn());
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

afterEach(() => vi.clearAllMocks());

describe('App boot', () => {
  it('shows the loading screen before data resolves', () => {
    const { container } = render(() => <App />);
    // The very first paint is the loading view.
    expect(appState().view).toBe('loading');
    expect(container.textContent).toContain('SideQuest');
  });

  it('boots into the main view with the carousel populated', async () => {
    render(() => <App />);
    await waitFor(() => expect(appState().view).toBe('main'));
    expect(appState().games).toHaveLength(2);
    expect(appState().categories).toHaveLength(1);
    expect(appState().selectedCategoryId).toBe('arcade');
  });
});

describe('App keyboard routing', () => {
  it('ArrowRight navigates the carousel to the next game', async () => {
    render(() => <App />);
    await waitFor(() => expect(appState().view).toBe('main'));
    expect(appState().selectedGameIndex).toBe(0);

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight' }));
    expect(appState().selectedGameIndex).toBe(1);
  });

  it('Escape opens the settings menu', async () => {
    render(() => <App />);
    await waitFor(() => expect(appState().view).toBe('main'));

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
    expect(appState().view).toBe('settings');
  });
});
