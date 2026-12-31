// SPDX-License-Identifier: GPL-3.0-or-later
/**
 * PlayStation games on a station with Xbox controllers: which button of theirs
 * sits where. This is the emulators' own standard mapping (PCSX2, DuckStation).
 */

import type { ControllerLayoutKey, Game, LaunchOption } from '../types';

export type PlayStationSymbol = 'cross' | 'circle' | 'square' | 'triangle';

/** A button of the PlayStation controller: one of the four symbols, or its printed name. */
export type PlayStationButton =
  PlayStationSymbol | 'L1' | 'R1' | 'L2' | 'R2' | 'L3' | 'R3' | 'SELECT' | 'START';

/** The sticks and the D-pad are the same on both. */
export const PLAYSTATION_BUTTONS: Partial<Record<ControllerLayoutKey, PlayStationButton>> = {
  a: 'cross',
  b: 'circle',
  x: 'square',
  y: 'triangle',
  lb: 'L1',
  rb: 'R1',
  lt: 'L2',
  rt: 'R2',
  leftStickPress: 'L3',
  rightStickPress: 'R3',
  view: 'SELECT',
  menu: 'START',
};

const SYMBOLS: Record<PlayStationSymbol, string> = {
  cross: '✕',
  circle: '○',
  square: '□',
  triangle: '△',
};

export function isPlayStationSymbol(button: PlayStationButton): button is PlayStationSymbol {
  return button in SYMBOLS;
}

const CONSOLES = { duckstation: 'PlayStation', pcsx2: 'PlayStation 2' } as const;

const consoleOf = (option: LaunchOption) =>
  option.type === 'pcsx2' || option.type === 'duckstation' ? CONSOLES[option.type] : null;

/**
 * The console whose buttons the running game talks about, else null. A
 * challenge starts the emulator from a program of its own: an `executable`
 * option of a game that otherwise runs in one counts, too.
 */
export function playStationConsole(
  game: Pick<Game, 'launchOptions'>,
  started: LaunchOption | null,
): string | null {
  if (started && started.type !== 'executable') return consoleOf(started);
  return game.launchOptions.map(consoleOf).find((c) => c !== null) ?? null;
}
