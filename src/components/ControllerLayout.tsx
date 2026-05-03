// SPDX-License-Identifier: GPL-3.0-or-later
import { createMemo, For } from 'solid-js';
import imgController from '@/assets/controller/controller_xboxseries.svg';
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
import type { ControllerLayoutKey, Game } from '../types';
import s from './ControllerLayout.module.css';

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
// matching side of the controller graphic.
const LEFT_SIDE: ControllerLayoutKey[] = [
  'lt',
  'lb',
  'leftStick',
  'leftStickPress',
  'dpad',
  'dpadUp',
  'dpadDown',
  'dpadLeft',
  'dpadRight',
  'view',
];
const RIGHT_SIDE: ControllerLayoutKey[] = [
  'rt',
  'rb',
  'y',
  'x',
  'b',
  'a',
  'rightStick',
  'rightStickPress',
  'menu',
];

export function hasControllerLayout(game: Game | null | undefined): boolean {
  return Object.values(game?.controllerLayout ?? {}).some((label) => !!label);
}

interface Props {
  layout: Game['controllerLayout'];
}

/** The game's button mapping around a controller graphic (in-game Help). */
export default function ControllerLayout(props: Props) {
  const bindings = (keys: ControllerLayoutKey[]) =>
    keys.flatMap((key) => {
      const label = props.layout[key];
      return label ? [{ key, label }] : [];
    });
  const left = createMemo(() => bindings(LEFT_SIDE));
  const right = createMemo(() => bindings(RIGHT_SIDE));

  return (
    <section class={s.layout} aria-label={t('help.controls')}>
      <h2 class={s.heading}>{t('help.controls')}</h2>
      <div class={s.diagram}>
        <ul class={`${s.side} ${s.sideLeft}`}>
          <For each={left()}>
            {(b) => (
              <li class={s.binding}>
                <span class={s.label}>{b.label}</span>
                <img class={s.icon} src={CONTROLS[b.key].src} alt={CONTROLS[b.key].name()} />
              </li>
            )}
          </For>
        </ul>
        <img class={s.controller} src={imgController} alt={t('controllerLayout.controllerAlt')} />
        <ul class={s.side}>
          <For each={right()}>
            {(b) => (
              <li class={s.binding}>
                <img class={s.icon} src={CONTROLS[b.key].src} alt={CONTROLS[b.key].name()} />
                <span class={s.label}>{b.label}</span>
              </li>
            )}
          </For>
        </ul>
      </div>
    </section>
  );
}
