// SPDX-License-Identifier: GPL-3.0-or-later
import type { Game, LaunchOption, PlayerUiState } from '../types';

type TilePlayer = Pick<PlayerUiState, 'enabled' | 'info' | 'saves' | 'personalSaves'>;

/** One tile of the launch-options picker. */
export interface LaunchTile {
  /** Index into `game.launchOptions`. */
  optionIndex: number;
  option: LaunchOption;
  /** A personal-save or `save: own` option while nobody is signed in: A opens the sign-in panel. */
  signIn: boolean;
  /**
   * Nobody is signed in and the option asks for a player (`signIn`): A opens
   * the sign-in panel, which starts the game once somebody signed in, or
   * (`suggested`) as a guest on X.
   */
  signInFirst: 'required' | 'suggested' | null;
  /** Starts on the signed-in player's own save: a personal-save or `save: own` option. */
  ownSave: boolean;
  /** The player has a save of the game. */
  filled: boolean;
  /** When it was last saved, if known. */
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
 * The picker's tiles: one per launch option. A personal-save option comes
 * first for a signed-in player: there is one save per game, and it is theirs.
 * It is hidden from guests, unless the game would have nothing else to start,
 * and on a station without personal saves (its index still counts, so option
 * numbers match the manifest everywhere). `shown` narrows them down to the
 * options a category lists for the game, in its order.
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
  const save = player.info ? player.saves.find((s) => s.game === game.id) : undefined;
  // Without player saves here `save: own` would be the shared game: only worth
  // a tile when it is all the game has.
  const others = game.launchOptions.some((o) => !o.personalSave && o.save !== 'own');
  return game.launchOptions.flatMap<LaunchTile>((option, optionIndex) => {
    const own = option.personalSave || option.save === 'own';
    if (option.personalSave && !player.personalSaves) return [];
    if (option.save === 'own' && !player.personalSaves && others) return [];
    const signIn = own && player.personalSaves && !player.info;
    const ownSave = own && player.personalSaves && !!player.info;
    return [
      {
        optionIndex,
        option,
        signIn,
        signInFirst: signIn || option.personalSave ? null : signInFirst(option, player),
        ownSave,
        filled: ownSave && save !== undefined,
        savedAt: (ownSave && save?.updatedAt) || null,
      },
    ];
  });
}
