// SPDX-License-Identifier: GPL-3.0-or-later
import { onCleanup, onMount } from 'solid-js';
import imgGuide from '@/assets/xbox_guide_outline.png';
import { t } from '../i18n';
import type { Game } from '../types';
import ControlHint from './ControlHint';
import s from './LaunchCountdown.module.css';

interface Props {
  game: Game;
  delaySecs: number;
  onLaunch: () => void;
  onCancel: () => void;
}

export default function LaunchCountdown(props: Props) {
  onMount(() => {
    const total = props.delaySecs * 1000;
    const start = Date.now();
    let launched = false;

    const id = setInterval(() => {
      const elapsed = Date.now() - start;
      const left = Math.max(0, total - elapsed);
      if (left <= 0 && !launched) {
        launched = true;
        clearInterval(id);
        props.onLaunch();
      }
    }, 100);

    onCleanup(() => clearInterval(id));
  });

  return (
    <div class={s.overlay}>
      <div class={s.content}>
        <div class={s.title}>
          {t('game.launching', { title: props.game.title })}
        </div>

        <div class={s.dots}>
          <span />
          <span />
          <span />
        </div>

        <div class={s.guideHint}>
          <img class={s.guideIcon} src={imgGuide} alt="Guide" />
          {t('game.pressGuideToExit')}
        </div>

        <button type="button" class={s.cancelHint} onClick={props.onCancel}>
          <ControlHint controls="b" label={t('hints.cancel')} />
        </button>
      </div>
    </div>
  );
}
