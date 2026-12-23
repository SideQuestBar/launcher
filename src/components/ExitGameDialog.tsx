// SPDX-License-Identifier: GPL-3.0-or-later
import { createEffect, createSignal, onCleanup, Show } from 'solid-js';
import { t } from '../i18n';
import ControlHint from './ControlHint';
import s from './ExitGameDialog.module.css';

/**
 * Tick interval (ms) for the auto-close countdown. We update at 5×/s so
 * the rendered "Auto closing in N…" string lands within ~200 ms of each
 * second boundary without burning CPU on a 60 fps re-render cadence.
 */
const COUNTDOWN_TICK_MS = 200;

/**
 * Visual variant. The layouts share identical typography and spacing - only
 * the heading, the danger button and the optional countdown line differ:
 *
 * - `exit`  : explicit exit-game confirmation. Heading is "Exit game?",
 *             body is the unsaved-progress warning, no countdown.
 * - `restart`: the same for closing the game to start it again.
 * - `idle`  : in-game idle "Still there?" prompt. Heading is "Still there?".
 *             When the countdown is armed, the body shows the live
 *             "Auto closing in N…" line. When the countdown is paused
 *             (user gave input), the body falls back to the same unsaved-
 *             progress warning the `exit` variant uses, while the
 *             "Still there?" heading stays visible - so the user can tell
 *             at a glance that the dialog originated from idle detection.
 */
export type ExitGameDialogVariant = 'exit' | 'restart' | 'idle';

interface Props {
  gameTitle: string;
  /** 0 = Close / Restart game (danger), 1 = Cancel / Return (pre-selected). */
  focusIndex: number;
  variant: ExitGameDialogVariant;
  /**
   * Total seconds for the auto-close countdown. Only consulted when
   * `variant === 'idle'`; ignored otherwise. 0 / undefined disables the
   * countdown line entirely.
   */
  countdownSecs?: number;
  /**
   * When `true` (and `variant === 'idle'` and `countdownSecs > 0`), the
   * timer is armed and ticks down. Flipping to `false` pauses the timer
   * but keeps the dialog mounted; flipping back to `true` re-arms the
   * timer from `countdownSecs`.
   */
  countdownActive?: boolean;
  /**
   * Label for the right (cancel/return) button. The caller sets this so
   * the same dialog can read "Cancel" for the exit confirmation,
   * "Return to game" when idle was triggered from gameplay, or
   * "Return to menu" when idle fired with the in-game menu already up.
   */
  cancelLabel: string;
  /** Triggered when the user picks the danger button (left). */
  onClose: () => void;
  /** Triggered when the user picks the cancel/return button (right). */
  onCancel: () => void;
  /**
   * Triggered when the auto-close countdown reaches zero on its own (no
   * user input). The launcher uses this to distinguish "user explicitly
   * picked Close Game" from "we lost contact with the player and the
   * timer ran out", so post-game side-effects like immediately arming
   * the slideshow only fire in the genuinely-idle case. Falls back to
   * `onClose` when omitted.
   */
  onAutoClose?: () => void;
}

export default function ExitGameDialog(props: Props) {
  const [remaining, setRemaining] = createSignal(Math.max(0, props.countdownSecs ?? 0));

  const isIdle = () => props.variant === 'idle';

  /**
   * Whether the countdown is currently running. Only relevant for the
   * idle variant; the exit variant never has a countdown.
   */
  const isCountingDown = () => {
    if (!isIdle()) return false;
    const secs = props.countdownSecs ?? 0;
    if (secs <= 0) return false;
    return props.countdownActive ?? true;
  };

  createEffect(() => {
    // Tracking these props inside the effect makes Solid re-run the body
    // whenever they change - flipping `countdownActive` to `true` therefore
    // re-arms a fresh timer; flipping to `false` (or unmount) tears it
    // down via the registered onCleanup.
    const secs = props.countdownSecs ?? 0;
    const active = isCountingDown();

    if (!active) {
      setRemaining(secs);
      return;
    }

    setRemaining(secs);
    const total = secs * 1000;
    // Monotonic, like every other elapsed-time measurement in the launcher:
    // a wall-clock step forward would otherwise end the countdown at once
    // and close the game.
    const start = performance.now();
    let fired = false;

    const id = setInterval(() => {
      const elapsed = performance.now() - start;
      const leftMs = Math.max(0, total - elapsed);
      const leftSecs = Math.ceil(leftMs / 1000);
      setRemaining(leftSecs);
      if (leftMs <= 0 && !fired) {
        fired = true;
        clearInterval(id);
        // Prefer the dedicated auto-close callback when one is provided
        // so the caller can tell user-confirmed close apart from timer
        // expiry. Fall back to onClose when the dialog is being used in
        // a non-idle context (e.g. someone re-uses the component for an
        // explicit confirmation that happens to specify a countdown).
        (props.onAutoClose ?? props.onClose)();
      }
    }, COUNTDOWN_TICK_MS);

    onCleanup(() => clearInterval(id));
  });

  const headingText = () => {
    if (isIdle()) return t('idle.stillThere');
    return props.variant === 'restart' ? t('playing.restartTitle') : t('playing.exitTitle');
  };

  return (
    <div class={s.overlay}>
      <div class={s.dialog} role="dialog" aria-modal="true" aria-label={headingText()}>
        <div class={s.gameTitle}>{props.gameTitle}</div>
        <div class={s.heading}>{headingText()}</div>

        <div class={s.warning}>{t('game.unsavedWarning')}</div>

        <Show when={isCountingDown()}>
          <div class={s.countdown} aria-live="polite">
            {t('idle.autoClosingIn', { secs: String(remaining()) })}
          </div>
        </Show>

        <div class={s.options}>
          <button
            type="button"
            class={s.option}
            classList={{ [s.optionFocused]: props.focusIndex === 0 }}
            onClick={props.onClose}
          >
            {props.variant === 'restart' ? t('playing.restartGame') : t('game.closeGameButton')}
          </button>
          <button
            type="button"
            class={s.option}
            classList={{ [s.optionFocused]: props.focusIndex === 1 }}
            onClick={props.onCancel}
          >
            {props.cancelLabel}
          </button>
        </div>

        <div class={s.hints}>
          <ControlHint controls="dpad-h" label={t('hints.navigate')} />
          <ControlHint controls="a" label={t('hints.confirm')} />
          <ControlHint controls="b" label={props.cancelLabel} />
        </div>
      </div>
    </div>
  );
}
