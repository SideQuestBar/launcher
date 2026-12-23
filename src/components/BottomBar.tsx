// SPDX-License-Identifier: GPL-3.0-or-later
import { createSignal, For, onCleanup, onMount, Show } from 'solid-js';
import gamepad1 from '../assets/gamepad1.png';
import gamepad2 from '../assets/gamepad2.png';
import gamepad3 from '../assets/gamepad3.png';
import gamepad4 from '../assets/gamepad4.png';
import { locale, t } from '../i18n';
import { onlyGame, useLauncherStore } from '../store';
import type { TimeFormat } from '../types';
import s from './BottomBar.module.css';
import ControlHint from './ControlHint';
import { leaderboardPeriodsSwitchable } from './LeaderboardPanel';

const GAMEPAD_IMAGES = [gamepad1, gamepad2, gamepad3, gamepad4];

function formatTime(d: Date, loc: string, fmt: TimeFormat) {
  return d.toLocaleTimeString(loc, {
    hour: '2-digit',
    minute: '2-digit',
    hour12: fmt === '12h',
    hourCycle: fmt === '12h' ? 'h12' : 'h23',
  });
}

export default function BottomBar() {
  const [state, actions] = useLauncherStore();
  const hasLaunchChoice = () => actions.currentLaunchTiles().length > 1;
  const isFavorite = () => {
    const id = actions.currentGame()?.id;
    return id !== undefined && state.player.favorites.includes(id);
  };
  const [time, setTime] = createSignal(formatTime(new Date(), locale(), state.uiConfig.timeFormat));

  onMount(() => {
    const id = setInterval(
      () => setTime(formatTime(new Date(), locale(), state.uiConfig.timeFormat)),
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
        <ControlHint controls={['ls-h', 'rs-h']} label={t('hints.spin')} />
        <ControlHint controls={['ls-v', 'rs-v']} label={t('hints.tilt')} />
        <ControlHint controls="b" label={t('hints.close')} />
      </Show>
      <Show
        when={state.view !== 'easter-egg' && !state.gameRunning && state.launchingGame === null}
      >
        <Show when={state.view === 'main' && state.launchPickerOpen}>
          <ControlHint controls="a" label={t('hints.launch')} />
          <ControlHint controls={['ls-h', 'dpad-h']} label={t('hints.navigate')} />
          <Show when={leaderboardPeriodsSwitchable()}>
            <ControlHint controls={['lb', 'rb']} label={t('hints.leaderboardPeriod')} />
          </Show>
          <ControlHint controls="b" label={t('hints.back')} />
        </Show>
        <Show when={state.view !== 'media' && state.view !== 'account' && !state.launchPickerOpen}>
          <ControlHint
            controls="a"
            label={hasLaunchChoice() ? t('hints.launchOptions') : t('hints.launch')}
          />
          <Show
            when={state.player.info && actions.currentGame() && !actions.currentGame()?.preview}
          >
            <ControlHint
              controls="rt"
              label={isFavorite() ? t('hints.unfavorite') : t('hints.favorite')}
            />
          </Show>
          <Show when={state.player.enabled}>
            <ControlHint
              controls="view"
              label={state.player.info ? t('hints.account') : t('hints.signIn')}
            />
          </Show>
          <ControlHint controls="x" label={t('hints.videoScreenshots')} />
          <ControlHint controls="y" label={t('hints.help')} />
          <ControlHint controls="start" label={t('menu.title')} />
          {/* No category hint here: GameCarousel draws LB / RB right next
              to the tabs they cycle. The horizontal navigate hint stays
              whenever the carousel is shown - only-game mode collapses it
              to one entry, but a locked category usually still has several. */}
          <Show when={!onlyGame(state)}>
            <ControlHint controls={['ls-h', 'dpad-h']} label={t('hints.navigate')} />
          </Show>
          <ControlHint controls={['ls-v', 'dpad-v']} label={t('hints.scroll')} />
        </Show>
        <Show when={state.view === 'media'}>
          <ControlHint controls={['b', 'x']} label={t('hints.close')} />
          <ControlHint controls={['ls-h', 'dpad-h']} label={t('hints.navigate')} />
        </Show>
      </Show>
      <Show when={state.uiConfig.showClock}>
        <span class={s.clock}>{time()}</span>
      </Show>
    </footer>
  );
}
