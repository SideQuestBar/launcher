// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from 'vitest';
import { t } from '../i18n';
import { launchOption, makeGame } from '../test-utils';
import type { LaunchOption } from '../types';
import { progressFate, savedText } from './progress';

const ps2 = (over: Partial<LaunchOption> = {}) =>
  launchOption({ type: 'pcsx2', isoPath: '/g/ico.iso', ...over } as Partial<LaunchOption>);

describe('progressFate', () => {
  const fates = (option: LaunchOption, game = makeGame({ launchOptions: [option] })) => [
    progressFate(game, option, true),
    progressFate(game, option, false),
  ];

  it('tells apart the memory cards of an emulated game', () => {
    expect(fates(ps2({ personalSave: true }))).toEqual(['account', null]);
    expect(fates(ps2())).toEqual(['shared', 'shared']);
    expect(fates(ps2({ memoryCards: 'done' } as Partial<LaunchOption>))).toEqual(['lost', 'lost']);
  });

  it('follows where an option starts, and who is playing', () => {
    expect(fates(launchOption({ save: 'own' }))).toEqual(['account', 'shared']);
    expect(fates(launchOption({ save: 'new' }))).toEqual(['account', 'lost']);
    expect(fates(launchOption({ save: 'shared' }))).toEqual(['shared', 'shared']);
    expect(fates(launchOption({ save: 'common' }))).toEqual(['shared', 'shared']);
    expect(fates(launchOption({ save: 'preset' }))).toEqual(['lost', 'lost']);
  });

  it('says nothing about a game it knows nothing about', () => {
    const option = launchOption();
    expect(fates(option)).toEqual([null, null]);
    const files = makeGame({ savedProgress: true, launchOptions: [option] });
    expect(fates(option, files)).toEqual(['account', 'shared']);
    // Memory cards are what this one saves on, not the files of a challenge.
    const cards = makeGame({
      savedProgress: true,
      launchOptions: [option, ps2({ personalSave: true })],
    });
    expect(fates(option, cards)).toEqual([null, null]);
  });
});

describe('savedText', () => {
  const now = new Date(2026, 9, 24, 23, 0);

  it('has the time of a save made today, else the day', () => {
    expect(savedText(new Date(2026, 9, 24, 21, 4).toISOString(), now)).toBe(
      t('launchOptions.savedToday', { time: '21:04' }),
    );
    expect(savedText(new Date(2026, 9, 23, 21, 4).toISOString(), now)).toBe('Saved Oct 23, 2026');
  });

  it('is still "saved" without a usable date', () => {
    expect(savedText(null, now)).toBe(t('launchOptions.saved'));
    expect(savedText('yesterday', now)).toBe(t('launchOptions.saved'));
  });
});
