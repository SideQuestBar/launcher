// SPDX-License-Identifier: GPL-3.0-or-later
import { createSignal, For, onCleanup, onMount, Show } from 'solid-js';
import gamepad1 from '../assets/gamepad1.png';
import gamepad2 from '../assets/gamepad2.png';
import gamepad3 from '../assets/gamepad3.png';
import gamepad4 from '../assets/gamepad4.png';
import { locale, t } from '../i18n';
import { useLauncherStore } from '../store';
import s from './BottomBar.module.css';
import ControlHint from './ControlHint';

const GAMEPAD_IMAGES = [gamepad1, gamepad2, gamepad3, gamepad4];

function formatTime(d: Date, loc: string) {
  return d.toLocaleTimeString(loc, { hour: '2-digit', minute: '2-digit' });
}

export default function BottomBar() {
  const [state] = useLauncherStore();
  const [time, setTime] = createSignal(formatTime(new Date(), locale()));

  onMount(() => {
    const id = setInterval(
      () => setTime(formatTime(new Date(), locale())),
      1000,
    );
    onCleanup(() => clearInterval(id));
  });

  return (
    <footer class={s.bottombar}>
      <div class={s.gamepads}>
        <For each={GAMEPAD_IMAGES}>
          {(img, i) => (
            <img
              src={img}
              class={s.gamepad}
              classList={{ [s.gamepadActive]: i() < state.controllerCount }}
              alt={t('gamepad.alt', { n: String(i() + 1) })}
            />
          )}
        </For>
      </div>
      <Show when={state.view === 'easter-egg'}>
        <ControlHint controls="b" label={t('hints.close')} />
      </Show>
      <Show
        when={
          state.view !== 'easter-egg' &&
          !state.gameRunning &&
          state.launchingGame === null
        }
      >
        <Show when={state.view !== 'media'}>
          <ControlHint controls="a" label={t('hints.launch')} />
          <ControlHint controls="x" label={t('hints.videoScreenshots')} />
          <ControlHint controls="y" label={t('hints.help')} />
          <ControlHint controls="start" label={t('menu.title')} />
          {/* Category + carousel-nav hints are meaningless in only-game mode
              (the carousel is hidden and category cycling is disabled). */}
          <Show when={state.onlyGameId === null}>
            <ControlHint controls={['lb', 'rb']} label={t('hints.category')} />
            <ControlHint
              controls={['ls-h', 'dpad-h']}
              label={t('hints.navigate')}
            />
          </Show>
          <ControlHint
            controls={['ls-v', 'dpad-v']}
            label={t('hints.scroll')}
          />
        </Show>
        <Show when={state.view === 'media'}>
          <ControlHint controls={['b', 'x']} label={t('hints.close')} />
          <ControlHint
            controls={['ls-h', 'dpad-h']}
            label={t('hints.navigate')}
          />
        </Show>
      </Show>
      <Show when={state.uiConfig.showClock}>
        <span class={s.clock}>{time()}</span>
      </Show>
    </footer>
  );
}
