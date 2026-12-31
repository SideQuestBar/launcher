// SPDX-License-Identifier: GPL-3.0-or-later
/** What becomes of a player's progress, and when their save was written. */

import { locale, t } from '../i18n';
import type { Game, LaunchOption, PlayerUiState } from '../types';

/**
 * - `account`: it is the signed-in player's own, on every station.
 * - `shared`: it stays on a save everybody plays on.
 * - `lost`: it is thrown away when the game closes.
 */
export type ProgressFate = 'account' | 'shared' | 'lost';

const isEmulator = (option: LaunchOption) =>
  option.type === 'pcsx2' || option.type === 'duckstation';

/**
 * What becomes of the progress made with `option`; null when the launcher
 * doesn't know (a game without saved progression). `keepsProgress`: somebody is
 * signed in, on a station that keeps players' saves. Mirrors
 * `memory_cards::prepare_launch`.
 */
export function progressFate(
  game: Pick<Game, 'savedProgress' | 'launchOptions'>,
  option: LaunchOption,
  keepsProgress: boolean,
): ProgressFate | null {
  if (option.personalSave) return keepsProgress ? 'account' : null;
  if (isEmulator(option) && 'memoryCards' in option && option.memoryCards) return 'lost';
  switch (option.save) {
    case 'preset':
      return 'lost';
    case 'shared':
    case 'common':
      return 'shared';
    case 'new':
      return keepsProgress ? 'account' : 'lost';
    case 'own':
      return keepsProgress ? 'account' : 'shared';
  }
  // The game's own files are the player's unless it keeps memory cards.
  const keepsFiles = game.savedProgress && !game.launchOptions.some((o) => o.personalSave);
  if (keepsFiles) return keepsProgress ? 'account' : 'shared';
  return isEmulator(option) ? 'shared' : null;
}

/** Whether a launch now reads and writes the player's own save. */
export const keepsProgress = (player: Pick<PlayerUiState, 'info' | 'personalSaves'>) =>
  player.info !== null && player.personalSaves;

/** "Saved today, 21:34", "Saved 24 Oct 2026", or "Saved" without a usable date. */
export function savedText(savedAt: string | null, now: Date = new Date()): string {
  const date = savedAt ? new Date(savedAt) : null;
  if (!date || Number.isNaN(date.getTime())) return t('launchOptions.saved');
  if (date.toDateString() === now.toDateString()) {
    const time = date.toLocaleTimeString(locale(), {
      hour: '2-digit',
      minute: '2-digit',
      hourCycle: 'h23',
    });
    return t('launchOptions.savedToday', { time });
  }
  return t('launchOptions.savedOn', {
    date: date.toLocaleDateString(locale(), { day: 'numeric', month: 'short', year: 'numeric' }),
  });
}
