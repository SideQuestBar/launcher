// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from 'vitest';
import type { ControllerLayoutKey } from '../types';
import { drawingHeight, leaderPoints, ROW, rowY } from './controllerDrawing';

type Point = [number, number];
const LEFT: ControllerLayoutKey[] = [
  'lt',
  'lb',
  'view',
  'leftStick',
  'leftStickPress',
  'dpadUp',
  'dpadLeft',
  'dpad',
  'dpadDown',
  'dpadRight',
];
const RIGHT: ControllerLayoutKey[] = [
  'rt',
  'rb',
  'menu',
  'y',
  'b',
  'a',
  'x',
  'rightStick',
  'rightStickPress',
];

const turn = (a: Point, b: Point, c: Point) =>
  Math.sign((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]));
const cross = (a: Point, b: Point, c: Point, d: Point) =>
  turn(a, b, c) * turn(a, b, d) < 0 && turn(c, d, a) * turn(c, d, b) < 0;

/** The pairs of `keys` whose lines cross with these rows next to the drawing. */
function crossings(keys: ControllerLayoutKey[], side: -1 | 1): string[] {
  const lines = keys.map((key, i) => leaderPoints(key, side, rowY(i, keys.length)));
  const found: string[] = [];
  lines.forEach((one, i) => {
    lines.slice(i + 1).forEach((other, j) => {
      const hit = one
        .slice(1)
        .some((_, a) =>
          other.slice(1).some((_, b) => cross(one[a], one[a + 1], other[b], other[b + 1])),
        );
      if (hit) found.push(`${keys[i]} x ${keys[i + 1 + j]}`);
    });
  });
  return found;
}

describe('the lines on the controller drawing', () => {
  it('leave level with their row, which are centred next to the drawing', () => {
    expect([0, 1, 2].map((i) => rowY(i, 3))).toEqual([-ROW, 0, ROW]);
    expect(leaderPoints('a', 1, 17).slice(0, 2)).toEqual([
      [140, 17],
      [126, 17],
    ]);
    expect(leaderPoints('lt', -1, 0)[0]).toEqual([-140, 0]);
  });

  it('never cross with all controls in use, nor with those of a PlayStation game', () => {
    expect(crossings(LEFT, -1)).toEqual([]);
    expect(crossings(RIGHT, 1)).toEqual([]);
    const directions = ['dpadUp', 'dpadLeft', 'dpadRight', 'dpadDown'];
    expect(
      crossings(
        LEFT.filter((key) => !directions.includes(key)),
        -1,
      ),
    ).toEqual([]);
  });

  it('has room for the rows, and for the controller when there are few', () => {
    expect(drawingHeight(10, 9)).toBe(10 * ROW);
    expect(drawingHeight(1, 2)).toBeGreaterThan(200);
  });
});
