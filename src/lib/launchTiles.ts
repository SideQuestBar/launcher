// SPDX-License-Identifier: GPL-3.0-or-later
import type { Game, LaunchOption, PlayerUiState } from '../types';

/** Personal memory-card slots per player and game (`PERSONAL_SLOTS` in Rust). */
export const PERSONAL_SLOTS = 3;

/** One tile of the launch-options picker. */
export interface LaunchTile {
  /** Index into `game.launchOptions`. */
  optionIndex: number;
  option: LaunchOption;
  /** 1-3 for one of the signed-in player's personal slots, else null. */
  slot: number | null;
  /** A personal-save or `save: own` option while nobody is signed in: A opens the sign-in panel. */
  signIn: boolean;
  /** The slot (or the player's own save) holds something. */
  filled: boolean;
  /** When the slot was last saved, if known. */
  savedAt: string | null;
}

/**
 * The picker's tiles: one per launch option, except that a personal-save
 * option becomes one tile per slot for a signed-in player - and is hidden
 * on a station without personal saves (its index still counts, so option
 * numbers match the manifest everywhere). `shown` narrows them down to the
 * options a category lists for the game, in its order.
 */
export function launchTiles(
  game: Game,
  player: Pick<PlayerUiState, 'info' | 'saves' | 'personalSaves'>,
  shown?: number[],
): LaunchTile[] {
  const tiles = allLaunchTiles(game, player);
  if (!shown) return tiles;
  return shown.flatMap((index) => tiles.filter((tile) => tile.optionIndex === index));
}

function allLaunchTiles(
  game: Game,
  player: Pick<PlayerUiState, 'info' | 'saves' | 'personalSaves'>,
): LaunchTile[] {
  return game.launchOptions.flatMap<LaunchTile>((option, optionIndex) => {
    if (option.personalSave && !player.personalSaves) return [];
    if (option.save === 'own') {
      // Without player saves here it would be the shared game: only worth a
      // tile when it is all the game has.
      const others = game.launchOptions.some((o) => !o.personalSave && o.save !== 'own');
      if (!player.personalSaves && others) return [];
      const save = player.saves.find((s) => s.game === game.id && s.slot === 1);
      return [
        {
          optionIndex,
          option,
          slot: null,
          signIn: player.personalSaves && !player.info,
          filled: !!player.info && save !== undefined,
          savedAt: (player.info && save?.updatedAt) || null,
        },
      ];
    }
    if (!option.personalSave) {
      return [{ optionIndex, option, slot: null, signIn: false, filled: false, savedAt: null }];
    }
    if (!player.info) {
      return [{ optionIndex, option, slot: null, signIn: true, filled: false, savedAt: null }];
    }
    return Array.from({ length: PERSONAL_SLOTS }, (_, i) => {
      const slot = i + 1;
      const save = player.saves.find((s) => s.game === game.id && s.slot === slot);
      return {
        optionIndex,
        option,
        slot,
        signIn: false,
        filled: save !== undefined,
        savedAt: save?.updatedAt ?? null,
      };
    });
  });
}
