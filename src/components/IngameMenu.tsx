import { t } from '../i18n';
import ControlHint from './ControlHint';
import s from './IngameMenu.module.css';

interface Props {
  gameTitle: string;
  /** 0 = Close Game, 1 = Cancel (pre-selected) */
  focusIndex: number;
  onClose: () => void;
  onCancel: () => void;
}

export default function IngameMenu(props: Props) {
  return (
    <div class={s.overlay}>
      <div class={s.dialog}>
        <div class={s.gameTitle}>{props.gameTitle}</div>

        <div class={s.warning}>{t('game.unsavedWarning')}</div>

        <div class={s.options}>
          <button
            type="button"
            class={s.option}
            classList={{ [s.optionFocused]: props.focusIndex === 0 }}
            onClick={props.onClose}
          >
            {t('game.closeGameButton')}
          </button>
          <button
            type="button"
            class={s.option}
            classList={{ [s.optionFocused]: props.focusIndex === 1 }}
            onClick={props.onCancel}
          >
            {t('hints.cancel')}
          </button>
        </div>

        <div class={s.hints}>
          <ControlHint controls="dpad-h" label={t('hints.navigate')} />
          <ControlHint controls="a" label={t('hints.confirm')} />
          <ControlHint controls="b" label={t('hints.cancel')} />
        </div>
      </div>
    </div>
  );
}
