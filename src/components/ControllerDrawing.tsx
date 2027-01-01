// SPDX-License-Identifier: GPL-3.0-or-later
import { For, type JSX } from 'solid-js';
import { t } from '../i18n';
import { drawingHeight, leaderPoints, rowY } from '../lib/controllerDrawing';
import type { ControllerLayoutKey } from '../types';
import s from './ControllerDrawing.module.css';

interface Props {
  /** The controls with a row next to the drawing, from the top. */
  left: ControllerLayoutKey[];
  right: ControllerLayoutKey[];
}

const DPAD: ControllerLayoutKey[] = ['dpad', 'dpadUp', 'dpadDown', 'dpadLeft', 'dpadRight'];

const BODY =
  'M-38-60H38C47-60 50-67 62-67C80-67 89-59 94-45C105-14 117 28 118 58C119 82 107 95 94 92C79 88 71 68 57 53C51 46 45 43 35 43H-35C-45 43-51 46-57 53C-71 68-79 88-94 92C-107 95-119 82-118 58C-117 28-105-14-94-45C-89-59-80-67-62-67C-50-67-47-60-38-60Z';

/**
 * An Xbox controller seen from the front, a line from each control the game
 * uses to its row on either side. The other controls stay dark.
 */
export default function ControllerDrawing(props: Props) {
  const height = () => drawingHeight(props.left.length, props.right.length);
  const on = (...keys: ControllerLayoutKey[]) =>
    keys.some((key) => props.left.includes(key) || props.right.includes(key));

  /** The part of a control that is lit when one of `keys` has a row. */
  const Part = (p: { keys: ControllerLayoutKey[]; class?: string; children: JSX.Element }) => (
    <g class={`${s.part} ${p.class ?? ''}`} classList={{ [s.on]: on(...p.keys) }}>
      {p.children}
    </g>
  );
  const Mirrored = (p: { children: JSX.Element }) => <g transform="scale(-1 1)">{p.children}</g>;
  const Bumper = () => (
    <path d="M40-66C45-76 54-80.5 66-80C84-79 95-67 100.5-50L97.5-47C91-62 80-70.5 62-70.5C51-70.5 47-64.5 43-63.5Z" />
  );
  const Trigger = () => (
    <path d="M52-83C52-94 57-100 67-99.5C80-99 88-90 91-74C82-81.5 69-84.5 52-83Z" />
  );
  const Stick = (p: { x: number; y: number }) => (
    <>
      <circle class={s.well} cx={p.x} cy={p.y} r="17" />
      <circle class={s.cap} cx={p.x} cy={p.y} r="12" />
      <circle class={s.dish} cx={p.x} cy={p.y} r="8" />
    </>
  );
  const Face = (p: { of: 'a' | 'b' | 'x' | 'y'; x: number; y: number }) => (
    <Part keys={[p.of]} class={s[p.of]}>
      <circle cx={p.x} cy={p.y} r="8.5" />
      <text x={p.x} y={p.y + 3.7}>
        {p.of.toUpperCase()}
      </text>
    </Part>
  );
  const Leaders = (p: { keys: ControllerLayoutKey[]; side: -1 | 1 }) => (
    <For each={p.keys}>
      {(key, i) => {
        const points = () => leaderPoints(key, p.side, rowY(i(), p.keys.length));
        const end = () => points()[points().length - 1];
        return (
          <g class={`${s.leader} ${s[`to-${key}`] ?? ''}`} data-leader={key}>
            <polyline
              points={points()
                .map((at) => at.join(','))
                .join(' ')}
            />
            <circle cx={end()[0]} cy={end()[1]} r="2.4" />
          </g>
        );
      }}
    </For>
  );

  return (
    <svg
      class={s.drawing}
      style={{ height: `${height() / 10}rem` }}
      viewBox={`-140 ${-height() / 2} 280 ${height()}`}
      role="img"
      aria-label={t('controllerLayout.controllerAlt')}
    >
      <defs>
        <linearGradient id="controller-body" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0" stop-color="#343945" />
          <stop offset="1" stop-color="#1b1e26" />
        </linearGradient>
      </defs>
      <Part keys={['rt']}>
        <Trigger />
      </Part>
      <Part keys={['rb']}>
        <Bumper />
      </Part>
      <Mirrored>
        <Part keys={['lt']}>
          <Trigger />
        </Part>
        <Part keys={['lb']}>
          <Bumper />
        </Part>
      </Mirrored>
      <path class={s.body} d={BODY} />
      <circle class={s.guide} cx="0" cy="-44" r="6.5" />

      <Part keys={['leftStick', 'leftStickPress']}>
        <Stick x={-58} y={-23} />
      </Part>
      <Part keys={['rightStick', 'rightStickPress']}>
        <Stick x={30} y={14} />
      </Part>
      <Part keys={DPAD}>
        <circle class={s.well} cx="-30" cy="14" r="17" />
        <path d="M-34.5 1.5h9v8h8v9h-8v8h-9v-8h-8v-9h8z" stroke-linejoin="round" />
      </Part>
      <Part keys={['view']}>
        <circle cx="-14" cy="-24" r="5" />
      </Part>
      <Part keys={['menu']}>
        <circle cx="14" cy="-24" r="5" />
      </Part>
      <Face of="y" x={58} y={-38} />
      <Face of="b" x={73} y={-23} />
      <Face of="a" x={58} y={-8} />
      <Face of="x" x={43} y={-23} />

      <Leaders keys={props.left} side={-1} />
      <Leaders keys={props.right} side={1} />
    </svg>
  );
}
