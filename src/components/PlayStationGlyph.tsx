// SPDX-License-Identifier: GPL-3.0-or-later
import { type JSX, Show } from 'solid-js';
import { t } from '../i18n';
import {
  isPlayStationSymbol,
  type PlayStationButton,
  type PlayStationSymbol,
} from '../lib/playstation';
import s from './PlayStationGlyph.module.css';

const SHAPES: Record<PlayStationSymbol, () => JSX.Element> = {
  cross: () => <path d="M10.5 10.5 21.5 21.5M21.5 10.5 10.5 21.5" />,
  circle: () => <circle cx="16" cy="16" r="6.4" />,
  square: () => <rect x="10.2" y="10.2" width="11.6" height="11.6" />,
  triangle: () => <path d="M16 9 22.6 20.4H9.4Z" />,
};

/** "Cross", or the name printed on the button (`L1`, `START`). */
export function playStationButtonName(button: PlayStationButton): string {
  return isPlayStationSymbol(button) ? t(`playing.${button}`) : button;
}

/** A button as it looks on a PlayStation controller. */
export default function PlayStationGlyph(props: { button: PlayStationButton }) {
  const symbol = () => (isPlayStationSymbol(props.button) ? props.button : null);
  return (
    <Show when={symbol()} fallback={<span class={s.key}>{props.button}</span>}>
      {(name) => (
        <svg
          class={`${s.symbol} ${s[name()]}`}
          viewBox="0 0 32 32"
          role="img"
          aria-label={playStationButtonName(name())}
        >
          <circle class={s.cap} cx="16" cy="16" r="15" />
          {SHAPES[name()]()}
        </svg>
      )}
    </Show>
  );
}
