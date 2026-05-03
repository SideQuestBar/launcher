// SPDX-License-Identifier: GPL-3.0-or-later
/**
 * Rules of the signed-in player, kept free of Tauri and DOM so they can be
 * unit-tested: when to sign out for inactivity, and what to tell the player
 * when they were signed out.
 */

export interface IdleSignOutInput {
  signedIn: boolean;
  gameRunning: boolean;
  launching: boolean;
  /** `remote.player.idleSignOutSecs`; 0 disables the timer. */
  idleSignOutSecs: number;
  /** Milliseconds since the last controller / keyboard input. */
  idleMs: number;
}

/**
 * The inactivity timer only runs on the menus: a game with no input (a long
 * cutscene) is left alone - the in-game idle handling closes it if configured,
 * and the timer starts over once the player is back on the menu.
 */
export function shouldSignOutForIdle(i: IdleSignOutInput): boolean {
  return (
    i.signedIn &&
    !i.gameRunning &&
    !i.launching &&
    i.idleSignOutSecs > 0 &&
    i.idleMs >= i.idleSignOutSecs * 1000
  );
}

/** i18n key of the notice shown when the player was signed out for `reason`. */
export function signOutNoticeKey(reason: string | null): string {
  switch (reason) {
    case 'user':
      return 'player.signedOut.user';
    case 'idle':
      return 'player.signedOut.idle';
    case 'replaced':
      return 'player.signedOut.replaced';
    case 'web':
      return 'player.signedOut.web';
    case 'expired':
      return 'player.signedOut.expired';
    default:
      return 'player.signedOut.other';
  }
}

/** Initials for a player without an avatar ("Ada Lovelace" → "AL"). */
export function playerInitials(name: string): string {
  const parts = name.trim().split(/\s+/).filter(Boolean);
  const letters = parts.length > 1 ? [parts[0], parts[parts.length - 1]] : parts.slice(0, 1);
  return letters
    .map((p) => Array.from(p)[0] ?? '')
    .join('')
    .toUpperCase();
}
