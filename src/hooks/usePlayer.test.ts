// SPDX-License-Identifier: GPL-3.0-or-later
// `toggleFavorite`: what is left of a request once another player signed in.

import { cleanup } from '@solidjs/testing-library';
import { invoke } from '@tauri-apps/api/core';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { t } from '../i18n';
import { renderWithStore } from '../test-utils';
import type { PlayerInfo } from '../types';
import { toggleFavorite } from './usePlayer';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
vi.mock('../lib/log', () => ({ log: { debug: vi.fn() }, logError: vi.fn() }));

const ada: PlayerInfo = { id: 'ada', name: 'Ada', image: null };
const bob: PlayerInfo = { id: 'bob', name: 'Bob', image: null };

describe('toggleFavorite', () => {
  let answer: { resolve: (favorites: string[]) => void; reject: (err: unknown) => void };

  beforeEach(() => {
    vi.useFakeTimers();
    vi.mocked(invoke).mockReset();
    vi.mocked(invoke).mockImplementation(
      () =>
        new Promise((resolve, reject) => {
          answer = { resolve, reject };
        }),
    );
  });

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
  });

  it('never gives a player the favourites of the one before', async () => {
    const { state, actions } = renderWithStore(() => null);
    actions.setPlayer({ info: ada, favorites: [] });
    const done = toggleFavorite(state, actions, 'celeste');
    expect(vi.mocked(invoke)).toHaveBeenCalledWith('player_toggle_favorite', { gameId: 'celeste' });

    actions.setPlayer({ info: bob, favorites: ['hk'] });
    answer.resolve(['celeste']);
    await done;
    expect(state.player.favorites).toEqual(['hk']);
  });

  it('says that it failed, but only to the player who asked', async () => {
    const { state, actions } = renderWithStore(() => null);
    actions.setPlayer({ info: ada });
    const failed = toggleFavorite(state, actions, 'celeste');
    answer.reject({ kind: 'player', message: 'network error' });
    await failed;
    expect(state.player.notice).toBe(t('player.favoriteFailed'));
    await vi.runAllTimersAsync();
    expect(state.player.notice).toBeNull();

    const ended = toggleFavorite(state, actions, 'celeste');
    actions.setPlayer({ info: null });
    answer.reject({ kind: 'player', message: 'the player session ended' });
    await ended;
    expect(state.player.notice).toBeNull();
  });
});
