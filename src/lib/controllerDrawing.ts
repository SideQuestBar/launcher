// SPDX-License-Identifier: GPL-3.0-or-later
/**
 * Where things are on the drawing of the controller (ControllerDrawing): its
 * centre is 0,0 and ten units are one rem, so that the lines meet the rows of
 * text on either side.
 */

import type { ControllerLayoutKey } from '../types';

type Point = [x: number, y: number];

/** The height of one row; `--row` in ControllerLayout.module.css. */
export const ROW = 34;
/** Half the drawing's width: where a line leaves for its row. */
const EDGE = 140;
/** Up to here a line is level with its row. */
const BEND = 126;
/** The controller itself, triggers included. */
const CONTROLLER_HEIGHT = 208;

/**
 * Where a line ends on its control, after the points it goes around others by.
 * No two lines cross while the rows are in the order of LEFT_SIDE and
 * RIGHT_SIDE (ControllerLayout).
 */
const TARGETS: Record<ControllerLayoutKey, Point[]> = {
  lt: [[-74, -91]],
  lb: [[-90, -66]],
  view: [
    [-90, -51.5],
    [-36, -51.5],
    [-17.5, -28],
  ],
  leftStick: [[-74.5, -26]],
  leftStickPress: [[-69, -10]],
  dpad: [[-37.5, 14]],
  dpadUp: [[-30, 7]],
  dpadLeft: [[-37.5, 14]],
  dpadDown: [[-30, 21]],
  dpadRight: [[-22.5, 14]],
  rt: [[74, -91]],
  rb: [[90, -66]],
  menu: [
    [90, -51.5],
    [36, -51.5],
    [17.5, -28],
  ],
  y: [[66.5, -38]],
  b: [[81.5, -23]],
  a: [[65, -3]],
  x: [
    [56, 10],
    [45.5, -15],
  ],
  rightStick: [[46.5, 17]],
  rightStickPress: [[41, 27]],
};

/** The middle of row `index` of `count`, the rows centred next to the drawing. */
export const rowY = (index: number, count: number) => (index - (count - 1) / 2) * ROW;

export const drawingHeight = (left: number, right: number) =>
  Math.max(left * ROW, right * ROW, CONTROLLER_HEIGHT);

/** The line from a row at height `y` to its control. */
export const leaderPoints = (key: ControllerLayoutKey, side: -1 | 1, y: number): Point[] => [
  [side * EDGE, y],
  [side * BEND, y],
  ...TARGETS[key],
];
