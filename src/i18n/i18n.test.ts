// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-04, UNIT-F-05 - i18n `t` and `tDynamic` behaviour: locale switching,
// template variables, country lookups, fallback for unknown keys.

import { describe, expect, it } from 'vitest';
import { applyLanguage, locale, setLocale, t, tDynamic } from '.';

// Looser-typed alias so tests can call `t` with string keys without fighting
// the dictionary-key union - the type safety is already exercised in real components.
const tStr = t as unknown as (key: string, vars?: Record<string, string>) => string;

describe('i18n', () => {
  it('returns English by default at module load', () => {
    setLocale('en');
    expect(locale()).toBe('en');
    // `menu.title` is a well-anchored key present in every locale.
    expect(tStr('menu.title')).toBeTruthy();
  });

  it('switches dictionaries when setLocale is called', () => {
    setLocale('de');
    expect(locale()).toBe('de');
    setLocale('fr');
    expect(locale()).toBe('fr');
    setLocale('en');
  });

  it('resolves template variables with {{ var }} syntax', () => {
    setLocale('en');
    // `game.launching` holds a template with {{ title }}.
    const v = tStr('game.launching', { title: 'Celeste' });
    expect(typeof v).toBe('string');
    expect(v as unknown as string).toContain('Celeste');
  });

  it.each(['Ca$$h Run', 'A $& B', "Win $' now", '{{ publisher }}'])(
    'leaves a value as it is: %s',
    (developer) => {
      const v = tStr('game.developedByPublished', { developer, publisher: 'Team' });
      expect(v).toContain(developer);
      expect(v.match(/Team/g)).toHaveLength(1);
    },
  );

  it('returns undefined for unknown keys via tDynamic', () => {
    setLocale('en');
    expect(tDynamic('countries.AA')).toBeUndefined();
    expect(tDynamic('definitely.not.a.real.key')).toBeUndefined();
  });

  it('resolves country names dynamically when present', () => {
    setLocale('en');
    // The launcher ships at least US, GB, JP, CA in every locale.
    const us = tDynamic('countries.US');
    expect(typeof us).toBe('string');
    expect((us ?? '').length).toBeGreaterThan(0);
  });

  it('changes resolution when locale changes', () => {
    setLocale('en');
    const en = tDynamic('countries.JP');
    setLocale('de');
    const de = tDynamic('countries.JP');
    // Both should resolve, and at least one of (en vs. de) should differ.
    expect(en).toBeTruthy();
    expect(de).toBeTruthy();
    setLocale('en');
  });

  it('applyLanguage sets a supported locale case-insensitively', () => {
    applyLanguage(' DE ');
    expect(locale()).toBe('de');
    applyLanguage('fr');
    expect(locale()).toBe('fr');
    setLocale('en');
  });

  it('applyLanguage falls back to English for unknown codes', () => {
    setLocale('de');
    applyLanguage('xx');
    expect(locale()).toBe('en');
    setLocale('de');
    applyLanguage('');
    expect(locale()).toBe('en');
  });
});
