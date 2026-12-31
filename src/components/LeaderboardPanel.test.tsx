// SPDX-License-Identifier: GPL-3.0-or-later
// The platform leaderboard on the right of the main screen: which one is
// shown (picker focus vs. the game's first), the debounced + cached fetch,
// LB / RB switching periods in the picker, the signed-in player's rows and
// the empty / unavailable states.

import { cleanup, fireEvent, screen } from '@solidjs/testing-library';
import { invoke } from '@tauri-apps/api/core';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { CACHE_MS, FETCH_DEBOUNCE_MS, RETRY_MS } from '../hooks/useLeaderboardPage';
import { setLocale } from '../i18n';
import { dispatch } from '../lib/eventBus';
import type { LeaderboardPage, LeaderboardPeriod } from '../lib/leaderboard';
import { launchOption, makeGame, renderWithStore } from '../test-utils';
import type { Category } from '../types';
import LeaderboardPanel from './LeaderboardPanel';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
const invokeMock = vi.mocked(invoke);

const game = makeGame({
  id: 'racer',
  launchOptions: [
    launchOption({ label: 'Story' }),
    launchOption({ label: 'Time trial', leaderboard: 'lb-trial' }),
    launchOption({ label: 'Arcade', leaderboard: 'lb-arcade' }),
  ],
});
const cats: Category[] = [{ id: 'all', label: 'All', gameIds: ['racer'] }];

function page(id: string, period: LeaderboardPeriod, over: Partial<LeaderboardPage> = {}) {
  return {
    leaderboard: {
      id,
      name: id === 'lb-trial' ? 'Best lap' : 'High score',
      order: id === 'lb-trial' ? 'asc' : 'desc',
      format: id === 'lb-trial' ? 'time' : 'number',
      decimals: id === 'lb-trial' ? 3 : 0,
      unit: id === 'lb-trial' ? null : 'pts',
      periods: ['day', 'month', 'all'],
    },
    period,
    entries: [
      { rank: 1, name: 'Alice', score: 61_234, me: false },
      { rank: 2, name: 'Bob', score: 62_000, me: false },
    ],
    me: null,
    total: 2,
    ...over,
  } as LeaderboardPage;
}

/** Answers `get_leaderboard` from `pages(id, period)`; counts the calls. */
function platform(pages: (id: string, period: LeaderboardPeriod) => LeaderboardPage | Error) {
  invokeMock.mockImplementation(async (cmd: string, args?: unknown) => {
    if (cmd !== 'get_leaderboard') return undefined;
    const { id, period } = args as { id: string; period: LeaderboardPeriod | null };
    const answer = pages(id, period ?? 'day');
    if (answer instanceof Error) throw { kind: 'player', message: answer.message };
    return answer;
  });
}

const calls = () => invokeMock.mock.calls.filter(([cmd]) => cmd === 'get_leaderboard');
const lastCall = () => calls()[calls().length - 1]?.[1];

function mount(enabled = true) {
  return renderWithStore(
    () => <LeaderboardPanel />,
    (a) => {
      a.setData([game], cats);
      a.setPlayer({ enabled });
    },
  );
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

describe('LeaderboardPanel', () => {
  it("shows the game's first leaderboard once the focus settles", async () => {
    platform((id, period) => page(id, period));
    mount();
    expect(calls()).toHaveLength(0);
    await vi.advanceTimersByTimeAsync(FETCH_DEBOUNCE_MS);
    expect(lastCall()).toEqual({ id: 'lb-trial', period: null });
    expect(screen.getByText('Best lap')).toBeInTheDocument();
    expect(screen.getByText('Alice')).toBeInTheDocument();
    expect(screen.getByText('1:01.234')).toBeInTheDocument();
    const periods = screen.getAllByTestId('leaderboard-period');
    expect(periods.map((p) => p.textContent)).toEqual(['Today', 'This month', 'All time']);
    expect(periods[0]).toHaveAttribute('aria-current', 'true');
  });

  it('shows what the game says about a run next to its score', async () => {
    platform((id, period) =>
      page(id, period, {
        entries: [
          { rank: 1, name: 'Alice', score: 61_234, detail: 'Skyline', me: false },
          { rank: 2, name: 'Bob', score: 62_000, detail: null, me: false },
        ],
        me: { rank: 14, score: 70_000, detail: 'Civic' },
      }),
    );
    mount();
    await vi.advanceTimersByTimeAsync(FETCH_DEBOUNCE_MS);
    const rows = screen.getAllByRole('listitem');
    expect(rows[0]).toHaveTextContent('1:01.234(Skyline)');
    expect(rows[1]?.textContent).not.toContain('(');
    expect(screen.getByTestId('leaderboard-you')).toHaveTextContent('1:10.000(Civic)');
  });

  it('stays hidden without player sign-in', async () => {
    platform((id, period) => page(id, period));
    mount(false);
    await vi.advanceTimersByTimeAsync(FETCH_DEBOUNCE_MS * 2);
    expect(calls()).toHaveLength(0);
    expect(screen.queryByTestId('leaderboard')).toBeNull();
  });

  it('follows the focused launch option and hides on one without a leaderboard', async () => {
    platform((id, period) => page(id, period));
    const { actions } = mount();
    await vi.advanceTimersByTimeAsync(FETCH_DEBOUNCE_MS);
    actions.openLaunchPicker();
    await vi.advanceTimersByTimeAsync(FETCH_DEBOUNCE_MS);
    expect(screen.queryByTestId('leaderboard')).toBeNull();
    actions.navigateLaunchOption('right');
    actions.navigateLaunchOption('right');
    await vi.advanceTimersByTimeAsync(FETCH_DEBOUNCE_MS);
    expect(screen.getByText('High score')).toBeInTheDocument();
    expect(screen.getByText('61,234 pts')).toBeInTheDocument();
  });

  it('debounces quick focus changes and serves recent pages from the cache', async () => {
    platform((id, period) => page(id, period));
    const { actions } = mount();
    actions.openLaunchPicker();
    actions.navigateLaunchOption('right');
    actions.navigateLaunchOption('right');
    await vi.advanceTimersByTimeAsync(FETCH_DEBOUNCE_MS);
    expect(calls().map(([, a]) => (a as { id: string }).id)).toEqual(['lb-arcade']);
    actions.navigateLaunchOption('left');
    await vi.advanceTimersByTimeAsync(FETCH_DEBOUNCE_MS);
    actions.navigateLaunchOption('right');
    await vi.advanceTimersByTimeAsync(FETCH_DEBOUNCE_MS);
    expect(calls()).toHaveLength(2);
    expect(screen.getByText('High score')).toBeInTheDocument();
    await vi.advanceTimersByTimeAsync(CACHE_MS);
    actions.navigateLaunchOption('left');
    actions.navigateLaunchOption('right');
    await vi.advanceTimersByTimeAsync(FETCH_DEBOUNCE_MS);
    expect(calls()).toHaveLength(3);
  });

  it('LB / RB switch the period in the picker', async () => {
    platform((id, period) => page(id, period));
    const { actions } = mount();
    actions.openLaunchPicker();
    actions.navigateLaunchOption('right');
    await vi.advanceTimersByTimeAsync(FETCH_DEBOUNCE_MS);
    dispatch('leaderboard_input', 'next');
    await vi.advanceTimersByTimeAsync(FETCH_DEBOUNCE_MS);
    expect(lastCall()).toEqual({ id: 'lb-trial', period: 'month' });
    expect(screen.getByText('This month')).toHaveAttribute('aria-current', 'true');
    dispatch('leaderboard_input', 'prev');
    dispatch('leaderboard_input', 'prev');
    await vi.advanceTimersByTimeAsync(FETCH_DEBOUNCE_MS);
    expect(lastCall()).toEqual({ id: 'lb-trial', period: 'all' });
  });

  const bar = () => screen.getByTestId('leaderboard-progress');
  const shown = () =>
    screen
      .getAllByTestId('leaderboard-period')
      .find((p) => p.getAttribute('aria-current') === 'true')?.textContent;

  it('shows the next period when the bar has run, with a new bar, and wraps around', async () => {
    platform((id, period) => page(id, period));
    mount();
    await vi.advanceTimersByTimeAsync(FETCH_DEBOUNCE_MS);
    for (const next of ['This month', 'All time', 'Today']) {
      const before = bar();
      fireEvent.animationEnd(before);
      await vi.advanceTimersByTimeAsync(FETCH_DEBOUNCE_MS);
      expect(shown()).toBe(next);
      expect(bar()).not.toBe(before);
    }
  });

  it('switches on the main screen, and the bar never skips a period still loading', async () => {
    platform((id, period) => page(id, period));
    mount();
    await vi.advanceTimersByTimeAsync(FETCH_DEBOUNCE_MS);
    dispatch('leaderboard_input', 'next');
    fireEvent.animationEnd(bar());
    await vi.advanceTimersByTimeAsync(FETCH_DEBOUNCE_MS);
    expect(shown()).toBe('This month');
  });

  it('adds up quick presses', async () => {
    platform((id, period) => page(id, period));
    mount();
    await vi.advanceTimersByTimeAsync(FETCH_DEBOUNCE_MS);
    dispatch('leaderboard_input', 'next');
    dispatch('leaderboard_input', 'next');
    await vi.advanceTimersByTimeAsync(FETCH_DEBOUNCE_MS);
    expect(shown()).toBe('All time');
    expect(calls()).toHaveLength(2);
  });

  it('pauses the bar while a panel covers the leaderboard', async () => {
    platform((id, period) => page(id, period));
    const { actions } = mount();
    actions.setView('main');
    await vi.advanceTimersByTimeAsync(FETCH_DEBOUNCE_MS);
    expect(bar().className).not.toMatch(/paused/);
    actions.setView('account');
    expect(bar().className).toMatch(/paused/);
  });

  it('has no bar with a single period', async () => {
    platform((id, period) => {
      const only = page(id, period);
      return { ...only, leaderboard: { ...only.leaderboard, periods: ['day'] } };
    });
    mount();
    await vi.advanceTimersByTimeAsync(FETCH_DEBOUNCE_MS);
    expect(screen.getByTestId('leaderboard')).toBeInTheDocument();
    expect(screen.queryByTestId('leaderboard-progress')).toBeNull();
  });

  it('comes back by itself after a failed switch', async () => {
    let reachable = true;
    platform((id, period) => (reachable ? page(id, period) : new Error('network error')));
    mount();
    await vi.advanceTimersByTimeAsync(FETCH_DEBOUNCE_MS);
    reachable = false;
    fireEvent.animationEnd(bar());
    await vi.advanceTimersByTimeAsync(FETCH_DEBOUNCE_MS);
    expect(screen.queryByTestId('leaderboard')).toBeNull();
    reachable = true;
    await vi.advanceTimersByTimeAsync(RETRY_MS + FETCH_DEBOUNCE_MS);
    expect(shown()).toBe('This month');
  });

  it("highlights the player's row, or adds theirs below the top", async () => {
    platform((id, period) =>
      id === 'lb-trial'
        ? page(id, period, {
            entries: [{ rank: 1, name: 'Alice', score: 61_234, me: true }],
            me: { rank: 1, score: 61_234 },
          })
        : page(id, period, { me: { rank: 17, score: 100 } }),
    );
    const { actions } = mount();
    await vi.advanceTimersByTimeAsync(FETCH_DEBOUNCE_MS);
    expect(screen.getByText('Alice').closest('li')?.className).toMatch(/me/);
    expect(screen.queryByTestId('leaderboard-you')).toBeNull();
    actions.openLaunchPicker();
    actions.navigateLaunchOption('left');
    await vi.advanceTimersByTimeAsync(FETCH_DEBOUNCE_MS);
    const you = screen.getByTestId('leaderboard-you');
    expect(you).toHaveTextContent('#17');
    expect(you).toHaveTextContent('You');
    expect(you).toHaveTextContent('100 pts');
  });

  it("never shows a visitor the previous player's page that came too late", async () => {
    const answers: Array<(page: LeaderboardPage) => void> = [];
    invokeMock.mockImplementation(() => new Promise((resolve) => answers.push(resolve)));
    const { actions } = mount();
    actions.setPlayer({ info: { id: 'ada', name: 'Ada', image: null } });
    await vi.advanceTimersByTimeAsync(FETCH_DEBOUNCE_MS);
    actions.setPlayer({ info: null });
    await vi.advanceTimersByTimeAsync(FETCH_DEBOUNCE_MS);
    expect(answers).toHaveLength(2);
    answers[1](page('lb-trial', 'day', { me: null }));
    answers[0](page('lb-trial', 'day', { me: { rank: 17, score: 61_234 } }));

    // To another leaderboard and back.
    actions.openLaunchPicker();
    await vi.advanceTimersByTimeAsync(0);
    expect(screen.queryByTestId('leaderboard')).toBeNull();
    actions.navigateLaunchOption('right');
    await vi.advanceTimersByTimeAsync(0);
    expect(screen.getByText('Best lap')).toBeInTheDocument();
    expect(screen.queryByTestId('leaderboard-you')).toBeNull();
  });

  it('says when nobody has a score yet, and hides when the platform is unreachable', async () => {
    let reachable = true;
    platform((id, period) =>
      reachable ? page(id, period, { entries: [], total: 0 }) : new Error('network error'),
    );
    const { actions } = mount();
    await vi.advanceTimersByTimeAsync(FETCH_DEBOUNCE_MS);
    expect(screen.getByText('No scores yet – be the first!')).toBeInTheDocument();
    reachable = false;
    actions.openLaunchPicker();
    actions.navigateLaunchOption('left');
    await vi.advanceTimersByTimeAsync(FETCH_DEBOUNCE_MS);
    expect(screen.queryByTestId('leaderboard')).toBeNull();
  });
});
