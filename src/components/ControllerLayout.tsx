// SPDX-License-Identifier: GPL-3.0-or-later
import { createMemo, For, Show } from 'solid-js';
import imgA from '@/assets/controller/xbox_button_color_a.svg';
import imgB from '@/assets/controller/xbox_button_color_b.svg';
import imgX from '@/assets/controller/xbox_button_color_x.svg';
import imgY from '@/assets/controller/xbox_button_color_y.svg';
import imgMenu from '@/assets/controller/xbox_button_menu.svg';
import imgView from '@/assets/controller/xbox_button_view.svg';
import imgDpad from '@/assets/controller/xbox_dpad.svg';
import imgDpadDown from '@/assets/controller/xbox_dpad_down.svg';
import imgDpadLeft from '@/assets/controller/xbox_dpad_left.svg';
import imgDpadRight from '@/assets/controller/xbox_dpad_right.svg';
import imgDpadUp from '@/assets/controller/xbox_dpad_up.svg';
import imgLB from '@/assets/controller/xbox_lb.svg';
import imgLT from '@/assets/controller/xbox_lt.svg';
import imgRB from '@/assets/controller/xbox_rb.svg';
import imgRT from '@/assets/controller/xbox_rt.svg';
import imgLs from '@/assets/controller/xbox_stick_l.svg';
import imgLsPress from '@/assets/controller/xbox_stick_l_press.svg';
import imgRs from '@/assets/controller/xbox_stick_r.svg';
import imgRsPress from '@/assets/controller/xbox_stick_r_press.svg';
import { t } from '../i18n';
import {
  isPlayStationSymbol,
  PLAYSTATION_BUTTONS,
  type PlayStationButton,
} from '../lib/playstation';
import type { ControllerLayoutKey, Game } from '../types';
import ControllerDrawing from './ControllerDrawing';
import s from './ControllerLayout.module.css';
import PlayStationGlyph, { playStationButtonName } from './PlayStationGlyph';

// Face buttons and bumpers/triggers carry their printed name; the rest are
// described in words so the alt text re-resolves with the locale.
const CONTROLS: Record<ControllerLayoutKey, { src: string; name: () => string }> = {
  a: { src: imgA, name: () => 'A' },
  b: { src: imgB, name: () => 'B' },
  x: { src: imgX, name: () => 'X' },
  y: { src: imgY, name: () => 'Y' },
  lb: { src: imgLB, name: () => 'LB' },
  rb: { src: imgRB, name: () => 'RB' },
  lt: { src: imgLT, name: () => 'LT' },
  rt: { src: imgRT, name: () => 'RT' },
  leftStick: { src: imgLs, name: () => t('controllerLayout.leftStick') },
  rightStick: { src: imgRs, name: () => t('controllerLayout.rightStick') },
  leftStickPress: { src: imgLsPress, name: () => t('controllerLayout.leftStickPress') },
  rightStickPress: { src: imgRsPress, name: () => t('controllerLayout.rightStickPress') },
  dpad: { src: imgDpad, name: () => t('controllerLayout.dpad') },
  dpadUp: { src: imgDpadUp, name: () => t('controllerLayout.dpadUp') },
  dpadDown: { src: imgDpadDown, name: () => t('controllerLayout.dpadDown') },
  dpadLeft: { src: imgDpadLeft, name: () => t('controllerLayout.dpadLeft') },
  dpadRight: { src: imgDpadRight, name: () => t('controllerLayout.dpadRight') },
  view: { src: imgView, name: () => t('controllerLayout.view') },
  menu: { src: imgMenu, name: () => t('controllerLayout.menu') },
};

// Split by the hand that operates the control, so each list sits on the
// matching side of the drawing, in the order that keeps its lines apart
// (TARGETS in lib/controllerDrawing.ts).
const LEFT_SIDE: ControllerLayoutKey[] = [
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
const RIGHT_SIDE: ControllerLayoutKey[] = [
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

export function hasControllerLayout(game: Game | null | undefined): boolean {
  return Object.values(game?.controllerLayout ?? {}).some((label) => !!label);
}

interface Props {
  layout: Game['controllerLayout'];
  /** The game talks about PlayStation buttons: show where each of them is. */
  playstation?: boolean;
}

interface Binding {
  key: ControllerLayoutKey;
  /** What it does in the game; null when the game doesn't say. */
  label: string | null;
  button: PlayStationButton | null;
}

/** What to call a button without an action: only the symbols have a name to learn. */
const buttonName = (button: PlayStationButton | null) =>
  button && isPlayStationSymbol(button) ? playStationButtonName(button) : null;

/** The game's button mapping around a drawing of the controller (in-game menu). */
export default function ControllerLayout(props: Props) {
  const bindings = (keys: ControllerLayoutKey[]) =>
    keys.flatMap<Binding>((key) => {
      const label = props.layout[key] || null;
      const button = (props.playstation && PLAYSTATION_BUTTONS[key]) || null;
      return label || button ? [{ key, label, button }] : [];
    });
  const left = createMemo(() => bindings(LEFT_SIDE));
  const right = createMemo(() => bindings(RIGHT_SIDE));

  const Label = (p: { of: Binding }) => (
    <Show
      when={p.of.label}
      fallback={<span class={`${s.label} ${s.name}`}>{buttonName(p.of.button)}</span>}
    >
      {(label) => (
        <span class={s.label}>
          {/* "Look behind / car missions" breaks after the slash, if it has to. */}
          <For each={label().split(' / ')}>
            {(part, i) => (
              <>
                {i() > 0 && ' '}
                <span class={s.part}>
                  {part}
                  {i() < label().split(' / ').length - 1 && ' /'}
                </span>
              </>
            )}
          </For>
        </span>
      )}
    </Show>
  );
  const Icon = (p: { of: Binding }) => (
    <img class={s.icon} src={CONTROLS[p.of.key].src} alt={CONTROLS[p.of.key].name()} />
  );
  // A column of its own, so that the labels line up.
  const Glyph = (p: { of: Binding }) => (
    <Show when={props.playstation}>
      <span class={s.glyph}>
        <Show when={p.of.button}>{(button) => <PlayStationGlyph button={button()} />}</Show>
      </span>
    </Show>
  );

  return (
    <section class={s.layout} aria-label={t('help.controls')}>
      <div class={s.diagram}>
        <ul class={`${s.side} ${s.sideLeft}`}>
          <For each={left()}>
            {(b) => (
              <li class={s.binding}>
                <Label of={b} />
                <Glyph of={b} />
                <Icon of={b} />
              </li>
            )}
          </For>
        </ul>
        <ControllerDrawing left={left().map((b) => b.key)} right={right().map((b) => b.key)} />
        <ul class={s.side}>
          <For each={right()}>
            {(b) => (
              <li class={s.binding}>
                <Icon of={b} />
                <Glyph of={b} />
                <Label of={b} />
              </li>
            )}
          </For>
        </ul>
      </div>
    </section>
  );
}
