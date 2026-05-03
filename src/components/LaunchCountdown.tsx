// SPDX-License-Identifier: GPL-3.0-or-later
import { onCleanup, onMount, Show } from 'solid-js';
import imgGuide from '@/assets/xbox_guide_outline.png';
import { t } from '../i18n';
import type { Game } from '../types';
import ControlHint from './ControlHint';
import s from './LaunchCountdown.module.css';

interface Props {
  game: Game;
  /** Which launch option is starting - only set for multi-option games. */
  optionLabel?: string | null;
  delaySecs: number;
  onLaunch: () => void;
  onCancel: () => void;
}

/**
 * Poll interval for the countdown. The dialog renders no visible tick
 * (no "3, 2, 1…" digits), so this just needs to be tight enough that the
 * launch fires close to `delaySecs` boundary - 100 ms means the launch is
 * at worst 100 ms late.
 */
const POLL_INTERVAL_MS = 100;

export default function LaunchCountdown(props: Props) {
  onMount(() => {
    const total = props.delaySecs * 1000;
    const start = performance.now();
    let launched = false;

    const id = setInterval(() => {
      const elapsed = performance.now() - start;
      const left = Math.max(0, total - elapsed);
      if (left <= 0 && !launched) {
        launched = true;
        clearInterval(id);
        props.onLaunch();
      }
    }, POLL_INTERVAL_MS);

    onCleanup(() => clearInterval(id));
  });

  return (
    <div class={s.overlay}>
      <div
        class={s.content}
        role="dialog"
        aria-modal="true"
        aria-label={t('game.launching', { title: props.game.title })}
      >
        <Show when={props.game.coverUrl}>
          {(src) => <img class={s.cover} src={src()} alt="" />}
        </Show>
        <div class={s.title}>{t('game.launching', { title: props.game.title })}</div>
        <Show when={props.optionLabel}>{(label) => <div class={s.option}>{label()}</div>}</Show>

        <div class={s.dots}>
          <span />
          <span />
          <span />
        </div>

        <div class={s.guideHint}>
          <img class={s.guideIcon} src={imgGuide} alt={t('controls.guideAlt')} />
          {t('game.pressGuideToExit')}
        </div>

        <button type="button" class={s.cancelHint} onClick={props.onCancel}>
          <ControlHint controls="b" label={t('hints.cancel')} />
        </button>
      </div>
    </div>
  );
}
