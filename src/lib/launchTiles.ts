// SPDX-License-Identifier: GPL-3.0-or-later
import type { Game, LaunchOption, PlayerUiState } from '../types';

type TilePlayer = Pick<PlayerUiState, 'enabled' | 'info' | 'saves' | 'personalSaves'>;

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
  /**
   * Nobody is signed in and the option asks for a player (`signIn`): A opens
   * the sign-in panel, which starts the game once somebody signed in, or
   * (`suggested`) as a guest on X.
   */
  signInFirst: 'required' | 'suggested' | null;
  /** The slot (or the player's own save) holds something. */
  filled: boolean;
  /** When the slot was last saved, if known. */
  savedAt: string | null;
}

/**
 * Whether `games` still has the launch options of `game`. A launch that waits,
 * for its countdown or for a sign-in, only has the number of its option.
 */
export function hasSameLaunchOptions(games: Game[], game: Game): boolean {
  const now = games.find((g) => g.id === game.id);
  return JSON.stringify(now?.launchOptions) === JSON.stringify(game.launchOptions);
}

/**
 * The picker's tiles: one per launch option, except that a personal-save
 * option becomes one tile per slot for a signed-in player, in front of the
 * others. It is hidden from guests, unless the game would have nothing else
 * to start, and on a station without personal saves (its index still counts,
 * so option numbers match the manifest everywhere). `shown` narrows them down
 * to the options a category lists for the game, in its order.
 */
export function launchTiles(game: Game, player: TilePlayer, shown?: number[]): LaunchTile[] {
  const all = allLaunchTiles(game, player);
  const tiles = shown
    ? shown.flatMap((index) => all.filter((tile) => tile.optionIndex === index))
    : all;
  const personal = tiles.filter((tile) => tile.option.personalSave);
  const others = tiles.filter((tile) => !tile.option.personalSave);
  if (!player.info) return others.length ? others : personal;
  return [...personal, ...others];
}

/** Only where players can sign in, and before anyone did. */
function signInFirst(option: LaunchOption, player: TilePlayer): LaunchTile['signInFirst'] {
  if (!player.enabled || player.info) return null;
  return option.signIn === 'required' || option.signIn === 'suggested' ? option.signIn : null;
}

function allLaunchTiles(game: Game, player: TilePlayer): LaunchTile[] {
  return game.launchOptions.flatMap<LaunchTile>((option, optionIndex) => {
    if (option.personalSave && !player.personalSaves) return [];
    if (option.save === 'own') {
      // Without player saves here it would be the shared game: only worth a
      // tile when it is all the game has.
      const others = game.launchOptions.some((o) => !o.personalSave && o.save !== 'own');
      if (!player.personalSaves && others) return [];
      const save = player.saves.find((s) => s.game === game.id && s.slot === 1);
      const signIn = player.personalSaves && !player.info;
      return [
        {
          optionIndex,
          option,
          slot: null,
          signIn,
          signInFirst: signIn ? null : signInFirst(option, player),
          filled: !!player.info && save !== undefined,
          savedAt: (player.info && save?.updatedAt) || null,
        },
      ];
    }
    if (!option.personalSave) {
      return [
        {
          optionIndex,
          option,
          slot: null,
          signIn: false,
          signInFirst: signInFirst(option, player),
          filled: false,
          savedAt: null,
        },
      ];
    }
    if (!player.info) {
      return [
        {
          optionIndex,
          option,
          slot: null,
          signIn: true,
          signInFirst: null,
          filled: false,
          savedAt: null,
        },
      ];
    }
    return Array.from({ length: PERSONAL_SLOTS }, (_, i) => {
      const slot = i + 1;
      const save = player.saves.find((s) => s.game === game.id && s.slot === slot);
      return {
        optionIndex,
        option,
        slot,
        signIn: false,
        signInFirst: null,
        filled: save !== undefined,
        savedAt: save?.updatedAt ?? null,
      };
    });
  });
}
