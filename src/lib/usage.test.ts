// SPDX-License-Identifier: GPL-3.0-or-later
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createSignInFunnel } from './signInFunnel';
import {
  addUsage,
  configureUsage,
  countGame,
  countUsage,
  flushUsage,
  USAGE_FLUSH_MS,
  USAGE_MAX_DIM,
  USAGE_MAX_PENDING,
  type UsageCount,
} from './usage';
import { createVisitTracker } from './visits';

describe('usage counters', () => {
  let sent: { counts: UsageCount[]; urgent: boolean }[];

  beforeEach(() => {
    vi.useFakeTimers();
    sent = [];
    configureUsage((counts, urgent) => sent.push({ counts, urgent }));
  });
  afterEach(() => {
    configureUsage(null);
    vi.useRealTimers();
  });

  it('adds up what was counted and hands it on after a while, once', () => {
    countUsage('visit');
    countUsage('visit');
    countUsage('screen_open', 'help');
    addUsage('browse_seconds', 41.6);
    expect(sent).toEqual([]);
    vi.advanceTimersByTime(USAGE_FLUSH_MS);
    expect(sent).toEqual([
      {
        urgent: false,
        counts: [
          { kind: 'visit', dim: '', n: 2 },
          { kind: 'screen_open', dim: 'help', n: 1 },
          { kind: 'browse_seconds', dim: '', n: 42 },
        ],
      },
    ]);
    vi.advanceTimersByTime(USAGE_FLUSH_MS * 3);
    expect(sent).toHaveLength(1);
  });

  it('hands on at once when asked to, and says when it is urgent', () => {
    countUsage('system_action', 'shutdown');
    flushUsage(true);
    expect(sent).toEqual([
      { urgent: true, counts: [{ kind: 'system_action', dim: 'shutdown', n: 1 }] },
    ]);
    flushUsage(true);
    expect(sent).toHaveLength(1);
  });

  it('leaves previews out and cuts an id that is too long', () => {
    countGame('game_view', { id: 'celeste', preview: false });
    countGame('game_view', { id: 'draft.preview', preview: true });
    countGame('game_launch', null);
    countGame('game_launch', { id: 'x'.repeat(200) });
    flushUsage();
    expect(sent[0]?.counts).toEqual([
      { kind: 'game_view', dim: 'celeste', n: 1 },
      { kind: 'game_launch', dim: 'x'.repeat(USAGE_MAX_DIM), n: 1 },
    ]);
  });

  it('keeps a bounded number of counters between two hand-overs', () => {
    for (let i = 0; i < USAGE_MAX_PENDING + 50; i++) countGame('game_view', { id: `game-${i}` });
    countGame('game_view', { id: 'game-0' });
    flushUsage();
    expect(sent[0]?.counts).toHaveLength(USAGE_MAX_PENDING);
    expect(sent[0]?.counts[0]).toEqual({ kind: 'game_view', dim: 'game-0', n: 2 });
  });

  it('never throws, whatever happens to the counts', () => {
    configureUsage(() => {
      throw new Error('the backend is gone');
    });
    countUsage('visit');
    expect(() => flushUsage()).not.toThrow();
    expect(() => addUsage('browse_seconds', Number.NaN)).not.toThrow();
    configureUsage(null);
    expect(() => countUsage('visit')).not.toThrow();
  });
});

describe('visits', () => {
  function tracker() {
    const log: string[] = [];
    const visits = createVisitTracker({
      visit: () => void log.push('visit'),
      visitEnd: (outcome) => void log.push(`visit_end:${outcome}`),
      inputUsed: (kind) => void log.push(`input_used:${kind}`),
      browsed: (seconds) => void log.push(`browse_seconds+${seconds}`),
    });
    return { log, visits };
  }

  it('starts with the first input and counts each kind of input once', () => {
    const { log, visits } = tracker();
    visits.input('gamepad', 1000);
    visits.input('gamepad', 2000);
    visits.input('keyboard', 3000);
    visits.input('gamepad', 4000);
    expect(log).toEqual(['visit', 'input_used:gamepad', 'input_used:keyboard']);
  });

  it('ends when the slideshow comes back, at the last input, without a game', () => {
    const { log, visits } = tracker();
    visits.input('gamepad', 10_000);
    visits.input('gamepad', 40_000);
    // The slideshow waited two more minutes for somebody.
    visits.slideshowStarted(40_000);
    expect(log.slice(2)).toEqual(['browse_seconds+30', 'visit_end:left']);
    visits.slideshowStarted(40_000);
    expect(log).toHaveLength(4);
    visits.input('pointer', 500_000);
    expect(log.slice(4)).toEqual(['visit', 'input_used:pointer']);
  });

  it('counts the time in the menus around a game, not the game', () => {
    const { log, visits } = tracker();
    visits.input('gamepad', 0);
    visits.gameStarted(20_000);
    visits.input('gamepad', 600_000);
    visits.gameEnded(900_000);
    visits.input('gamepad', 905_000);
    visits.slideshowStarted(905_000);
    expect(log).toEqual([
      'visit',
      'input_used:gamepad',
      'browse_seconds+20',
      'browse_seconds+5',
      'visit_end:played',
    ]);
  });

  it('counts nothing for a game nobody walked up for, or a game closed for inactivity', () => {
    const { log, visits } = tracker();
    visits.gameStarted(1000);
    visits.gameEnded(2000);
    visits.slideshowStarted(0);
    expect(log).toEqual([]);
    visits.input('gamepad', 10_000);
    visits.gameStarted(11_000);
    visits.gameEnded(700_000);
    // The last input was during the game.
    visits.slideshowStarted(300_000);
    expect(log).toEqual(['visit', 'input_used:gamepad', 'browse_seconds+1', 'visit_end:played']);
  });

  it('caps a station that was left on in the menus', () => {
    const { log, visits } = tracker();
    visits.input('keyboard', 0);
    visits.gameStarted(5 * 3600_000);
    expect(log).toContain('browse_seconds+3600');
  });
});

describe('sign-in funnel', () => {
  function funnel() {
    const steps: string[] = [];
    return { steps, f: createSignInFunnel((step) => void steps.push(step)) };
  }

  it('counts each step once per opening, however often the code was renewed', () => {
    const { steps, f } = funnel();
    f.opened(false);
    f.codeShown();
    f.expired();
    f.codeShown();
    f.expired();
    f.declined();
    f.approved();
    f.closed();
    expect(steps).toEqual(['opened', 'code_shown', 'expired', 'declined', 'approved']);
  });

  it('tells leaving from playing as a guest', () => {
    const { steps, f } = funnel();
    f.opened(true);
    f.unreachable();
    f.closed();
    f.opened(true);
    f.guest();
    f.closed();
    expect(steps).toEqual([
      'opened_for_launch',
      'unreachable',
      'closed',
      'opened_for_launch',
      'guest',
    ]);
  });

  it('counts nothing while the panel is not open', () => {
    const { steps, f } = funnel();
    f.codeShown();
    f.approved();
    f.guest();
    f.closed();
    expect(steps).toEqual([]);
  });
});
