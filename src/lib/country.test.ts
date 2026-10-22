// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-03 - country resolver. UI-23/24 (real codes and unknown fallback).

import { beforeAll, describe, expect, it } from 'vitest';
import { setLocale } from '../i18n';
import { formatCountries, resolveCountry } from './country';

beforeAll(() => {
  setLocale('en');
});

describe('resolveCountry', () => {
  it('maps ISO alpha-2 code to regional-indicator flag pair', () => {
    const jp = resolveCountry('JP');
    expect(jp.flag).toBe('\u{1F1EF}\u{1F1F5}'); // 🇯🇵
    expect(jp.name.length).toBeGreaterThan(0);
  });

  it('handles US (sanity check)', () => {
    const us = resolveCountry('US');
    expect(us.flag).toBe('\u{1F1FA}\u{1F1F8}'); // 🇺🇸
  });

  it('uses the hand-crafted tag-sequence flag for ENG', () => {
    const eng = resolveCountry('ENG');
    expect(eng.flag).toBe('\u{1F3F4}\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}');
  });

  it('handles SCT and WAL similarly', () => {
    expect(resolveCountry('SCT').flag).toBe(
      '\u{1F3F4}\u{E0067}\u{E0062}\u{E0073}\u{E0063}\u{E0074}\u{E007F}',
    );
    expect(resolveCountry('WAL').flag).toBe(
      '\u{1F3F4}\u{E0067}\u{E0062}\u{E0077}\u{E006C}\u{E0073}\u{E007F}',
    );
  });

  it('is case-insensitive for input', () => {
    const lower = resolveCountry('jp');
    const upper = resolveCountry('JP');
    expect(lower.flag).toBe(upper.flag);
  });

  it('trims whitespace before lookup', () => {
    const trimmed = resolveCountry('  JP  ');
    expect(trimmed.flag).toBe('\u{1F1EF}\u{1F1F5}');
  });

  it('falls back to raw input with no flag for unknown codes', () => {
    const r = resolveCountry('XX');
    expect(r.name).toBe('XX');
    expect(r.flag).toBe('');
  });

  it('falls back gracefully for non-2-letter input', () => {
    const r = resolveCountry('hello');
    expect(r.flag).toBe('');
  });

  it('returns empty flag for empty input', () => {
    const r = resolveCountry('');
    expect(r.flag).toBe('');
  });

  it('formatCountries joins every resolved entry', () => {
    setLocale('en');
    expect(formatCountries(['CA', 'XX'])).toBe('Canada \u{1F1E8}\u{1F1E6} · XX');
    expect(formatCountries([])).toBe('');
  });
});
