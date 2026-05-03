// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-15 - `formatDuration`. Pins the bucketing/formatting boundaries used
// by the in-game menu's Total and This-session playtime lines so a refactor
// can't silently shift the "<1m" / "Xm" / "Xh" / "Xh Ym" cut-offs. Strings are
// sourced from the en locale dictionary; the seam between the buckets is the
// load-bearing contract, not the literal English glyphs.

import { describe, expect, it } from 'vitest';
import { formatDuration } from './formatDuration';

describe('formatDuration', () => {
  it('zero seconds maps to the "<1m" bucket', () => {
    expect(formatDuration(0)).toBe('<1m');
  });

  it('sub-minute durations stay in the "<1m" bucket', () => {
    expect(formatDuration(1)).toBe('<1m');
    expect(formatDuration(30)).toBe('<1m');
    expect(formatDuration(59)).toBe('<1m');
  });

  it('60s is the boundary into the minutes bucket', () => {
    expect(formatDuration(60)).toBe('1m');
  });

  it('formats minutes-only durations (no hours rollover)', () => {
    expect(formatDuration(90)).toBe('1m');
    expect(formatDuration(599)).toBe('9m');
    expect(formatDuration(3599)).toBe('59m');
  });

  it('3600s is the boundary into the hours bucket', () => {
    // Exactly one hour with no leftover minutes - uses the hours-only string.
    expect(formatDuration(3600)).toBe('1h');
  });

  it('formats mixed hours + minutes durations', () => {
    expect(formatDuration(3661)).toBe('1h 1m');
    expect(formatDuration(7325)).toBe('2h 2m');
  });

  it('drops the minute component when an exact multiple of an hour', () => {
    expect(formatDuration(7200)).toBe('2h');
  });

  it('handles a full day without crashing', () => {
    expect(formatDuration(86400)).toBe('24h');
  });

  it('clamps negative input to zero', () => {
    expect(formatDuration(-1)).toBe('<1m');
    expect(formatDuration(-3600)).toBe('<1m');
  });

  it('clamps NaN / Infinity to zero (defensive)', () => {
    expect(formatDuration(Number.NaN)).toBe('<1m');
    expect(formatDuration(Number.POSITIVE_INFINITY)).toBe('<1m');
  });
});
