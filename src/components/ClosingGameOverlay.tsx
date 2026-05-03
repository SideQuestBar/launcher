import { t } from '../i18n';
import s from './ClosingGameOverlay.module.css';

interface Props {
  gameTitle: string;
}

export default function ClosingGameOverlay(props: Props) {
  return (
    <div class={s.overlay}>
      <div class={s.content}>
        <div class={s.title}>
          {t('game.closing', { title: props.gameTitle })}
        </div>
        <div class={s.dots}>
          <span />
          <span />
          <span />
        </div>
      </div>
    </div>
  );
}
