// SPDX-License-Identifier: GPL-3.0-or-later
// The player panel: QR sign-in states (waiting, approved, expired, not gone
// through, unreachable) and the signed-in view.

import { cleanup, fireEvent, screen } from '@solidjs/testing-library';
import { invoke } from '@tauri-apps/api/core';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { setLocale } from '../i18n';
import { configureUsage, flushUsage } from '../lib/usage';
import { launchOption, makeGame, renderWithStore } from '../test-utils';
import type { PlayerLogin, PlayerLoginStatus } from '../types';
import AccountPanel from './AccountPanel';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
const invokeMock = vi.mocked(invoke);

const login = (id: string): PlayerLogin => ({
  id,
  code: `CODE-${id}`,
  url: `https://web.example/link?code=${id}`,
  expiresAt: '2026-10-25T20:05:00.000Z',
  pollIntervalSecs: 2,
});

/** `player_login_start` hands out L1, L2, …; polls answer from `statuses`. */
function platform(statuses: PlayerLoginStatus[], opts: { startFails?: number } = {}) {
  let started = 0;
  let failures = opts.startFails ?? 0;
  invokeMock.mockImplementation(async (cmd: string) => {
    if (cmd === 'player_login_start') {
      if (failures > 0) {
        failures--;
        throw { kind: 'player', message: 'network error' };
      }
      started++;
      return login(`L${started}`);
    }
    if (cmd === 'player_login_poll') return statuses.shift() ?? 'pending';
    return undefined;
  });
  return { starts: () => started };
}

function mount() {
  const onSignOut = vi.fn();
  const r = renderWithStore(
    () => <AccountPanel onSignOut={onSignOut} />,
    (actions) => {
      actions.setPlayer({ enabled: true });
      actions.setView('account');
    },
  );
  return { ...r, onSignOut };
}

beforeEach(() => {
  setLocale('en');
  vi.useFakeTimers();
  invokeMock.mockReset();
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe('AccountPanel sign-in', () => {
  it('shows the QR code and the code, and closes once the player approved', async () => {
    platform(['pending', 'approved']);
    const { state, container } = mount();
    await vi.advanceTimersByTimeAsync(0);
    expect(screen.getByText('CODE-L1')).toBeInTheDocument();
    expect(screen.getByText(/web\.example\/link/)).toBeInTheDocument();
    expect(container.querySelector('svg')).not.toBeNull();

    await vi.advanceTimersByTimeAsync(2000);
    expect(invokeMock).toHaveBeenCalledWith('player_login_poll', { id: 'L1' });
    expect(state.view).toBe('account');
    await vi.advanceTimersByTimeAsync(2000);
    expect(state.view).toBe('main');
  });

  it('replaces an expired login with a new code', async () => {
    const p = platform(['expired']);
    mount();
    await vi.advanceTimersByTimeAsync(0);
    await vi.advanceTimersByTimeAsync(2000);
    expect(p.starts()).toBe(2);
    expect(screen.getByText('CODE-L2')).toBeInTheDocument();
  });

  it("says so when the sign-in didn't go through, with a fresh code", async () => {
    platform(['cancelled']);
    mount();
    await vi.advanceTimersByTimeAsync(0);
    await vi.advanceTimersByTimeAsync(2000);
    expect(screen.getByText(/didn't go through/)).toBeInTheDocument();
    expect(screen.getByText('CODE-L2')).toBeInTheDocument();
  });

  it('lists what signing in is good for next to the code', async () => {
    platform([]);
    const { container } = mount();
    await vi.advanceTimersByTimeAsync(0);
    expect(screen.getByText('CODE-L1')).toBeInTheDocument();
    expect(screen.getByText('Share screenshots')).toBeInTheDocument();
    expect(screen.getByText('Track your play time')).toBeInTheDocument();
    expect(screen.getByText('Pin your favourites')).toBeInTheDocument();
    // Cloud saves are off here, so they aren't promised.
    expect(container.querySelector('[data-benefit="saves"]')).toBeNull();
    expect(screen.queryByTestId('account-stats')).toBeNull();
  });

  it('promises saved games only where personal saves work', async () => {
    platform([]);
    const { actions } = mount();
    actions.setPlayer({ personalSaves: true });
    await vi.advanceTimersByTimeAsync(0);
    expect(screen.getByText('Keep your saves')).toBeInTheDocument();
  });

  it('keeps the benefits visible while the platform is unreachable', async () => {
    platform([], { startFails: 1 });
    mount();
    await vi.advanceTimersByTimeAsync(0);
    expect(screen.getByText(/Can't reach SideQuest/)).toBeInTheDocument();
    expect(screen.getByTestId('account-benefits')).toBeInTheDocument();
  });

  it('retries while the platform is unreachable', async () => {
    const p = platform([], { startFails: 1 });
    mount();
    await vi.advanceTimersByTimeAsync(0);
    expect(screen.getByText(/Can't reach SideQuest/)).toBeInTheDocument();
    await vi.advanceTimersByTimeAsync(5000);
    expect(p.starts()).toBe(1);
    expect(screen.getByText('CODE-L1')).toBeInTheDocument();
  });

  it('stops polling once closed', async () => {
    platform([]);
    const { unmount } = mount();
    await vi.advanceTimersByTimeAsync(0);
    unmount();
    const calls = invokeMock.mock.calls.length;
    await vi.advanceTimersByTimeAsync(10_000);
    expect(invokeMock.mock.calls.length).toBe(calls);
  });
});

describe('AccountPanel usage counters', () => {
  let counted: string[];
  beforeEach(() => {
    counted = [];
    configureUsage((counts) => {
      for (const c of counts) counted.push(`${c.kind}:${c.dim}`);
    });
  });
  afterEach(() => configureUsage(null));

  it('counts the steps of a sign-in once each, whatever the code did meanwhile', async () => {
    platform(['expired', 'cancelled', 'pending', 'approved']);
    mount();
    await vi.advanceTimersByTimeAsync(0);
    await vi.advanceTimersByTimeAsync(8000);
    flushUsage();
    expect(counted).toEqual([
      'signin:opened',
      'signin:code_shown',
      'signin:expired',
      'signin:declined',
      'signin:approved',
    ]);
  });

  it('counts a panel that was left, and a platform that could not be reached', async () => {
    platform([], { startFails: 1 });
    const { unmount } = mount();
    await vi.advanceTimersByTimeAsync(0);
    unmount();
    flushUsage();
    expect(counted).toEqual(['signin:opened', 'signin:unreachable', 'signin:closed']);
  });
});

describe('AccountPanel before a launch', () => {
  const race = makeGame({
    id: 'race',
    launchOptions: [
      launchOption({ label: 'Time trial', leaderboard: 'board-1', signIn: 'suggested' }),
      launchOption({ label: 'Tournament', signIn: 'required' }),
    ],
  });

  function mountFor(optionIndex: number, guest: boolean) {
    const onSignedIn = vi.fn();
    const onGuest = vi.fn();
    const r = renderWithStore(
      () => <AccountPanel onSignOut={vi.fn()} onSignedIn={onSignedIn} onGuest={onGuest} />,
      (actions) => {
        actions.setData([race], [{ id: 'all', label: 'All', gameIds: ['race'] }]);
        actions.setPlayer({ enabled: true });
        actions.askSignInToLaunch({ gameId: 'race', optionIndex, slot: null, guest });
      },
    );
    return { ...r, onSignedIn, onGuest };
  }

  it('says why, offers to play as a guest, and hands over once signed in', async () => {
    platform(['approved']);
    const { onSignedIn, onGuest } = mountFor(0, true);
    await vi.advanceTimersByTimeAsync(0);
    expect(screen.getByTestId('login-reason').textContent).toMatch(/leaderboard/);
    fireEvent.click(screen.getByText('Play without signing in'));
    expect(onGuest).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(2000);
    expect(onSignedIn).toHaveBeenCalledTimes(1);
  });

  it('starts the game when the sign-in reaches the store before the poll answers', async () => {
    platform([]);
    const { actions, onSignedIn } = mountFor(1, false);
    await vi.advanceTimersByTimeAsync(0);
    actions.setPlayer({ info: { id: 'u1', name: 'Ada', image: null } });
    expect(onSignedIn).toHaveBeenCalledTimes(1);
  });

  it('has no guest play where sign-in is required', async () => {
    platform([]);
    mountFor(1, false);
    await vi.advanceTimersByTimeAsync(0);
    expect(screen.getByTestId('login-reason').textContent).toMatch(/Sign in to play/);
    expect(screen.queryByText('Play without signing in')).toBeNull();
  });

  it('says nothing of a launch when opened with View', async () => {
    platform([]);
    mount();
    await vi.advanceTimersByTimeAsync(0);
    expect(screen.queryByTestId('login-reason')).toBeNull();
    expect(screen.queryByText('Play without signing in')).toBeNull();
  });
});

describe('AccountPanel signed in', () => {
  it('shows the player and signs out on request', async () => {
    platform([]);
    const { onSignOut, actions } = mount();
    actions.setPlayer({ info: { id: 'u1', name: 'Ada Lovelace', image: null } });
    await vi.advanceTimersByTimeAsync(0);
    expect(screen.getByText('Ada Lovelace')).toBeInTheDocument();
    expect(screen.getByText('AL')).toBeInTheDocument();
    fireEvent.click(screen.getByText('Sign out'));
    expect(onSignOut).toHaveBeenCalledTimes(1);
  });

  const signIn = (actions: ReturnType<typeof mount>['actions']) =>
    actions.setPlayer({ info: { id: 'u1', name: 'Ada Lovelace', image: null } });

  it("shows the player's play time, last and most played game", async () => {
    platform([]);
    const { actions } = mount();
    signIn(actions);
    actions.setPlayer({
      favorites: ['celeste', 'ico'],
      stats: {
        playtimeSecs: 5400,
        sessions: 6,
        games: 3,
        lastPlayed: {
          game: 'ico',
          title: 'ICO',
          endedAt: '2026-10-24T21:00:00.000Z',
          playtimeSecs: 600,
        },
        mostPlayed: { game: 'celeste', title: 'Celeste', endedAt: null, playtimeSecs: 3600 },
      },
    });
    await vi.advanceTimersByTimeAsync(0);
    const stats = screen.getByTestId('account-stats');
    expect(stats).toHaveTextContent('Play time1h 30m');
    expect(stats).toHaveTextContent('Games played3');
    expect(stats).toHaveTextContent('Favourites2');
    expect(stats).toHaveTextContent(/Last playedICO.*2026/);
    expect(stats).toHaveTextContent('Most playedCeleste1h');
    expect(screen.queryByTestId('account-benefits')).toBeNull();
  });

  it('says so when the player has not played yet', async () => {
    platform([]);
    const { actions } = mount();
    signIn(actions);
    actions.setPlayer({
      stats: { playtimeSecs: 0, sessions: 0, games: 0, lastPlayed: null, mostPlayed: null },
    });
    await vi.advanceTimersByTimeAsync(0);
    expect(screen.getByText(/Nothing played yet/)).toBeInTheDocument();
    expect(screen.getByTestId('account-stats')).toHaveTextContent('Play time0Games played0');
    expect(screen.queryByText('Last played')).toBeNull();
  });

  it('falls back to the explanation without stats (older platform)', async () => {
    platform([]);
    const { actions } = mount();
    signIn(actions);
    await vi.advanceTimersByTimeAsync(0);
    expect(screen.getByTestId('account-stats')).toHaveTextContent(/saved to your profile/);
    expect(screen.queryByText('Play time')).toBeNull();
  });
});
