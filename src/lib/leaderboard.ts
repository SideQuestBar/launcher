// SPDX-License-Identifier: GPL-3.0-or-later
/**
 * Pure rules of the leaderboard panel: which platform leaderboard a screen
 * shows, switching its period, and how a score reads. The wire types mirror
 * the station protocol's `GET /leaderboards/{id}` (web platform repo,
 * `docs/station-protocol.md`), passed through by `get_leaderboard`.
 */

import type { Game } from '../types';
import type { LaunchTile } from './launchTiles';

export const LEADERBOARD_PERIODS = ['day', 'month', 'year', 'all'] as const;
export type LeaderboardPeriod = (typeof LEADERBOARD_PERIODS)[number];

export interface LeaderboardInfo {
  id: string;
  name: string;
  description?: string;
  /** `desc`: higher is better; `asc`: lower is better (times). */
  order: 'asc' | 'desc';
  /** `time`: the score is milliseconds. */
  format: 'number' | 'time';
  /** Fraction digits shown (of seconds, for `time`); 0-3. */
  decimals: number;
  unit?: string | null;
  periods: LeaderboardPeriod[];
}

export interface LeaderboardEntry {
  rank: number;
  name: string;
  score: number;
  /** What the game says about the run (the skater, the car); absent on an older platform. */
  detail?: string | null;
  /** The signed-in player's row. */
  me: boolean;
}

export interface LeaderboardPage {
  leaderboard: LeaderboardInfo;
  period: LeaderboardPeriod;
  entries: LeaderboardEntry[];
  me: { rank: number; score: number; detail?: string | null } | null;
  total: number;
}

/**
 * The leaderboard on screen: with the launch-options picker open, the
 * focused option's (none if it has none); otherwise the first option on
 * offer that has one.
 */
export function leaderboardToShow(
  game: Game | undefined,
  tiles: LaunchTile[],
  pickerOpen: boolean,
  selectedIndex: number,
): string | null {
  if (!game) return null;
  if (pickerOpen) return tiles[selectedIndex]?.option.leaderboard ?? null;
  return tiles.find((tile) => tile.option.leaderboard)?.option.leaderboard ?? null;
}

/** The period after (or before) `current` among the enabled ones, wrapping. */
export function cyclePeriod(
  periods: LeaderboardPeriod[],
  current: LeaderboardPeriod | null,
  dir: 'next' | 'prev',
): LeaderboardPeriod | null {
  if (periods.length === 0) return current;
  const at = current === null ? 0 : periods.indexOf(current);
  const from = Math.max(at, 0);
  const step = dir === 'next' ? 1 : -1;
  return periods[(((from + step) % periods.length) + periods.length) % periods.length] ?? null;
}

const clampDecimals = (d: number) => Math.min(3, Math.max(0, Math.trunc(d) || 0));

/** Milliseconds as `m:ss.SSS` (`h:mm:ss.SSS` from an hour), `decimals` digits. */
export function formatTime(ms: number, decimals: number): string {
  const d = clampDecimals(decimals);
  const sign = ms < 0 ? '-' : '';
  // Floored to the precision shown: a time never reads better than it was.
  const unit = 10 ** (3 - d);
  const total = Math.floor(Math.abs(ms) / unit) * unit;
  const hours = Math.floor(total / 3_600_000);
  const minutes = Math.floor((total % 3_600_000) / 60_000);
  const seconds = Math.floor((total % 60_000) / 1000);
  const fraction =
    d > 0
      ? `.${String(total % 1000)
          .padStart(3, '0')
          .slice(0, d)}`
      : '';
  const ss = String(seconds).padStart(2, '0');
  return hours > 0
    ? `${sign}${hours}:${String(minutes).padStart(2, '0')}:${ss}${fraction}`
    : `${sign}${minutes}:${ss}${fraction}`;
}

/** A score as the leaderboard defines it, in the UI locale. */
export function formatScore(
  score: number,
  board: Pick<LeaderboardInfo, 'format' | 'decimals' | 'unit'>,
  locale: string,
): string {
  if (board.format === 'time') return formatTime(score, board.decimals);
  const d = clampDecimals(board.decimals);
  const n = new Intl.NumberFormat(locale, {
    minimumFractionDigits: d,
    maximumFractionDigits: d,
  }).format(score);
  const unit = board.unit?.trim();
  return unit ? `${n} ${unit}` : n;
}
