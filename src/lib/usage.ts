// SPDX-License-Identifier: GPL-3.0-or-later
/**
 * Counters of what is done on the launcher's own screens, for the operator's
 * statistics (remote management, `remote/usage.rs`): how often a screen was
 * opened, a game looked at, the sign-in panel left again. Only how often:
 * a count carries no time of its own, no order and nothing about who was at
 * the station, also when a player is signed in. Never pass a player's id or
 * name, or anything somebody typed, as `dim`.
 *
 * Counting can't fail and never waits: counts are added up here and handed to
 * the backend every few seconds. Without remote management they go nowhere.
 */
import { invoke } from '@tauri-apps/api/core';
import type { Game } from '../types';

/**
 * Every counter, with what one more of it means. The platform has the same
 * list (`shared/utils/station-usage.ts` in the web repository) and ignores
 * what it doesn't know: add a counter there too.
 */
export const USAGE_COUNTERS = {
  visit: 'Somebody came to the station: the first input after the slideshow (or after start)',
  visit_end: 'The slideshow came back after a visit: with a game played in between, or without',
  browse_seconds: 'Seconds spent in the menus during visits, not counting the time in games',
  input_used: 'A kind of input was used during a visit (once per visit and kind)',
  category_open: 'A category tab was switched to',
  game_view: 'A game stayed selected for a few seconds, or was acted on',
  game_media: "A game's screenshots were opened",
  game_options: "A game's launch options were opened",
  game_launch: 'A game was started from the launcher',
  launch_cancel: 'The countdown before a launch was cancelled',
  game_help: "A game's help was opened from its in-game menu",
  screen_open: 'A screen of the menu was opened',
  signin: 'A step of signing in on the station',
  signout: 'A player was signed out: by themselves, or for inactivity',
  favorite: 'The favourite button: added, removed, or pressed with nobody signed in',
  leaderboard_period: "The leaderboard's period was switched by hand",
  easter_egg: 'The easter egg code was entered',
  ingame_menu: 'The in-game menu was opened, or one of its entries or tabs picked',
  exit_dialog: '"Exit game?" was shown, confirmed or cancelled',
  restart_dialog: '"Restart game?" was shown, confirmed or cancelled',
  idle_prompt: '"Still there?" during a game: shown, answered, or the game closed',
  setting_change: 'A preference was changed',
  system_action: 'Restart or shutdown was confirmed in the menu',
} as const;

export type UsageKind = keyof typeof USAGE_COUNTERS;

/** What a counter is split by. `string`: a game's or a category's id. */
export interface UsageDims {
  visit: undefined;
  visit_end: 'played' | 'left';
  browse_seconds: undefined;
  input_used: 'gamepad' | 'keyboard' | 'pointer';
  category_open: string;
  game_view: string;
  game_media: string;
  game_options: string;
  game_launch: string;
  launch_cancel: string;
  game_help: string;
  screen_open: 'menu' | 'help' | 'about' | 'licenses' | 'preferences' | 'account';
  signin:
    | 'opened'
    | 'opened_for_launch'
    | 'code_shown'
    | 'unreachable'
    | 'approved'
    | 'declined'
    | 'expired'
    | 'guest'
    | 'closed';
  signout: 'user' | 'idle';
  favorite: 'added' | 'removed' | 'guest';
  leaderboard_period: undefined;
  easter_egg: undefined;
  ingame_menu:
    | 'opened'
    | 'resume'
    | 'restart'
    | 'settings'
    | 'help'
    | 'leaderboard'
    | 'about'
    | 'exit';
  exit_dialog: 'shown' | 'confirmed' | 'cancelled';
  restart_dialog: 'shown' | 'confirmed' | 'cancelled';
  idle_prompt: 'shown' | 'returned' | 'closed' | 'auto_closed';
  setting_change: 'volume' | 'vibration_on' | 'vibration_off';
  system_action: 'restart_launcher' | 'restart' | 'shutdown';
}

/** The counters that are about one game. */
export type GameUsageKind = {
  [K in UsageKind]: string extends UsageDims[K] ? K : never;
}[Exclude<UsageKind, 'category_open'>];

export interface UsageCount {
  kind: string;
  dim: string;
  n: number;
}

/** How long counts wait here before they are handed on. */
export const USAGE_FLUSH_MS = 10_000;
/** Counters kept between two hand-overs; more than a session of browsing makes. */
export const USAGE_MAX_PENDING = 200;
/** A game or category id is shorter; anything longer is cut. */
export const USAGE_MAX_DIM = 64;

type Send = (counts: UsageCount[], urgent: boolean) => void;

const toBackend: Send = (counts, urgent) => {
  void invoke('usage_count', { counts, urgent }).catch(() => {});
};

// Off under Vitest: the suites that count the backend calls a component makes
// would see these too. `configureUsage` switches it on for the tests of this.
let send: Send | null = import.meta.env.MODE === 'test' ? null : toBackend;
const pending = new Map<string, number>();
let timer: ReturnType<typeof setTimeout> | undefined;

/** Tests: where the counts go (`null`: nowhere). Forgets what waits. */
export function configureUsage(next: Send | null): void {
  if (timer !== undefined) clearTimeout(timer);
  timer = undefined;
  pending.clear();
  send = next;
}

function add(kind: string, dim: string | undefined, n: number): void {
  try {
    if (!send || !Number.isFinite(n) || n < 1) return;
    const key = `${kind}\n${(dim ?? '').slice(0, USAGE_MAX_DIM)}`;
    if (!pending.has(key) && pending.size >= USAGE_MAX_PENDING) return;
    pending.set(key, (pending.get(key) ?? 0) + Math.round(n));
    timer ??= setTimeout(() => flushUsage(), USAGE_FLUSH_MS);
  } catch {
    // Statistics are never worth an error on the screen.
  }
}

/**
 * Hands what was counted to the backend now. `urgent`: it writes it down at
 * once, before a restart or shutdown that is about to happen.
 */
export function flushUsage(urgent = false): void {
  try {
    if (timer !== undefined) clearTimeout(timer);
    timer = undefined;
    if (!send || pending.size === 0) return;
    const counts = [...pending].map(([key, n]) => {
      const at = key.indexOf('\n');
      return { kind: key.slice(0, at), dim: key.slice(at + 1), n };
    });
    pending.clear();
    send(counts, urgent);
  } catch {
    // As above.
  }
}

/** One more of `kind`. */
export function countUsage<K extends UsageKind>(
  kind: K,
  ...dim: UsageDims[K] extends undefined ? [] : [dim: UsageDims[K]]
): void {
  add(kind, dim[0], 1);
}

/** `amount` more of a counter that adds up something else than occurrences (seconds). */
export function addUsage(kind: 'browse_seconds', amount: number): void {
  add(kind, undefined, amount);
}

/**
 * One more of a counter about `game`. Not for a preview: a draft an admin
 * tries out is no game of the station yet, and its id would say which.
 */
export function countGame(kind: GameUsageKind, game: Pick<Game, 'id' | 'preview'> | null): void {
  if (!game || game.preview) return;
  add(kind, game.id, 1);
}
