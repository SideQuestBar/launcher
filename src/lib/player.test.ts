// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from 'vitest';
import { playerInitials, shouldSignOutForIdle, signOutNoticeKey } from './player';

const base = {
  signedIn: true,
  gameRunning: false,
  launching: false,
  idleSignOutSecs: 300,
  idleMs: 300_000,
};

describe('shouldSignOutForIdle', () => {
  it('signs out a player idle on the menus for the configured time', () => {
    expect(shouldSignOutForIdle(base)).toBe(true);
    expect(shouldSignOutForIdle({ ...base, idleMs: 299_999 })).toBe(false);
  });

  it('never runs during a game, a launch, without a player or when disabled', () => {
    expect(shouldSignOutForIdle({ ...base, gameRunning: true })).toBe(false);
    expect(shouldSignOutForIdle({ ...base, launching: true })).toBe(false);
    expect(shouldSignOutForIdle({ ...base, signedIn: false })).toBe(false);
    expect(shouldSignOutForIdle({ ...base, idleSignOutSecs: 0, idleMs: 1e9 })).toBe(false);
  });
});

describe('signOutNoticeKey', () => {
  it('maps the platform reasons and falls back for unknown ones', () => {
    expect(signOutNoticeKey('replaced')).toBe('player.signedOut.replaced');
    expect(signOutNoticeKey('idle')).toBe('player.signedOut.idle');
    expect(signOutNoticeKey('web')).toBe('player.signedOut.web');
    expect(signOutNoticeKey('something-new')).toBe('player.signedOut.other');
    expect(signOutNoticeKey(null)).toBe('player.signedOut.other');
  });
});

describe('playerInitials', () => {
  it('uses the first and last name', () => {
    expect(playerInitials('Ada Lovelace')).toBe('AL');
    expect(playerInitials('  ada  ')).toBe('A');
    expect(playerInitials('Jean Luc Picard')).toBe('JP');
    expect(playerInitials('')).toBe('');
  });
});
