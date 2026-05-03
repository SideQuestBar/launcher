import cx from 'clsx';
import { For, Show } from 'solid-js';
import { t } from '../i18n';
import { useLauncherStore } from '../store';
import s from './ScreenshotCarousel.module.css';

interface Props {
  screenshots: string[];
}

export default function ScreenshotCarousel(props: Props) {
  const [state] = useLauncherStore();

  return (
    <div class={s.screenshotCarousel}>
      <div class={s.screenshotViewport}>
        <div
          class={s.screenshotTrack}
          style={{
            transform: `translateY(calc(-${state.selectedScreenshotIndex} * 100%))`,
          }}
        >
          <For each={props.screenshots}>
            {(url, i) => (
              <div class={s.screenshotSlide}>
                <img
                  src={url}
                  alt={t('screenshot.alt', { n: String(i() + 1) })}
                  draggable={false}
                />
              </div>
            )}
          </For>
        </div>
      </div>

      <Show when={props.screenshots.length > 1}>
        <div class={s.screenshotDots}>
          <For each={props.screenshots}>
            {(_, i) => (
              <div
                class={cx(s.screenshotDot, {
                  [s.active]: i() === state.selectedScreenshotIndex,
                })}
              />
            )}
          </For>
        </div>
      </Show>
    </div>
  );
}
