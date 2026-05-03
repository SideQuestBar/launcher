// SPDX-License-Identifier: GPL-3.0-or-later
import { For, Show } from 'solid-js';
import imgA from '@/assets/xbox_button_a_outline.png';
import imgB from '@/assets/xbox_button_b_outline.png';
import imgStart from '@/assets/xbox_button_start_outline.png';
import imgX from '@/assets/xbox_button_x_outline.png';
import imgY from '@/assets/xbox_button_y_outline.png';
import imgDpadH from '@/assets/xbox_dpad_horizontal_outline.png';
import imgDpadV from '@/assets/xbox_dpad_vertical_outline.png';
import imgGuide from '@/assets/xbox_guide_outline.png';
import imgLB from '@/assets/xbox_lb_outline.png';
import imgRB from '@/assets/xbox_rb_outline.png';
import imgLsH from '@/assets/xbox_stick_l_horizontal.png';
import imgLsV from '@/assets/xbox_stick_l_vertical.png';
import imgRsH from '@/assets/xbox_stick_r_horizontal.png';
import imgRsV from '@/assets/xbox_stick_r_vertical.png';
import s from './ControlHint.module.css';

export type Control =
  | 'a'
  | 'b'
  | 'x'
  | 'y'
  | 'lb'
  | 'rb'
  | 'dpad-h'
  | 'dpad-v'
  | 'ls-h'
  | 'ls-v'
  | 'rs-h'
  | 'rs-v'
  | 'guide'
  | 'start';

const ICONS: Record<Control, { src: string; alt: string }> = {
  a: { src: imgA, alt: 'A' },
  b: { src: imgB, alt: 'B' },
  x: { src: imgX, alt: 'X' },
  y: { src: imgY, alt: 'Y' },
  lb: { src: imgLB, alt: 'LB' },
  rb: { src: imgRB, alt: 'RB' },
  'dpad-h': { src: imgDpadH, alt: 'D-pad left/right' },
  'dpad-v': { src: imgDpadV, alt: 'D-pad up/down' },
  'ls-h': { src: imgLsH, alt: 'Left stick left/right' },
  'ls-v': { src: imgLsV, alt: 'Left stick up/down' },
  'rs-h': { src: imgRsH, alt: 'Right stick left/right' },
  'rs-v': { src: imgRsV, alt: 'Right stick up/down' },
  guide: { src: imgGuide, alt: 'Guide' },
  start: { src: imgStart, alt: 'Start' },
};

interface Props {
  controls: Control | Control[];
  label?: string;
}

export default function ControlHint(props: Props) {
  const badges = () => (Array.isArray(props.controls) ? props.controls : [props.controls]);

  return (
    <span class={s.hint}>
      <For each={badges()}>
        {(ctrl) => (
          <span class={s.badge}>
            <img src={ICONS[ctrl].src} alt={ICONS[ctrl].alt} />
          </span>
        )}
      </For>
      <Show when={props.label}>{props.label}</Show>
    </span>
  );
}
