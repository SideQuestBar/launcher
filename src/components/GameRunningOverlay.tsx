import { Show } from 'solid-js';
import imgGuide from '@/assets/xbox_guide_outline.png';
import { t } from '../i18n';
import ControlHint from './ControlHint';
import s from './GameRunningOverlay.module.css';

interface Props {
  gameTitle: string;
  ingameMenuActive: boolean;
}

export default function GameRunningOverlay(props: Props) {
  return (
    <div class={s.overlay}>
      <div class={s.content}>
        <div class={s.label}>{t('game.currentlyPlaying')}</div>
        <div class={s.title}>{props.gameTitle}</div>

        <Show
          when={props.ingameMenuActive}
          fallback={
            <div class={s.hint}>
              <img class={s.guideIcon} src={imgGuide} alt="Guide" />
              {t('game.pressGuideToOpenMenu')}
            </div>
          }
        >
          <div class={s.actions}>
            <ControlHint controls="a" label={t('hints.returnToGame')} />
            <ControlHint controls="b" label={t('hints.closeGame')} />
          </div>
        </Show>
      </div>
    </div>
  );
}
