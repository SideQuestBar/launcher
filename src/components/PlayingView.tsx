// SPDX-License-Identifier: GPL-3.0-or-later
import { type Component, Match, Show, Switch } from 'solid-js';
import imgGuide from '@/assets/xbox_guide_outline.png';
import { t } from '../i18n';
import { formatDuration } from '../lib/formatDuration';
import type { Game, InGameMenuConfig, PlayerUiState, PlayingPhase, StartedOption } from '../types';
import InGameMenu, { type PlayingMenuItem } from './InGameMenu';
import s from './PlayingView.module.css';

interface Props {
  phase: PlayingPhase;
  game: Game | null;
  /** The launch option it was started with. */
  started: StartedOption | null;
  player: PlayerUiState;
  /** Seconds on this game on this station: earlier sessions and the current one. */
  stationSecs: number;
  /** Seconds in the current session. */
  sessionSecs: number;
  /** Whether the in-game menu is currently visible (Guide pressed). */
  menuActive: boolean;
  menuItems: PlayingMenuItem[];
  selectedMenuIndex: number;
  menuConfig: InGameMenuConfig;
  /** The game's `help.md`, already rendered. */
  helpHtml: string;
  /** The launcher's own help, already rendered. */
  generalHelpHtml: string;
  onMenuItemClicked: (id: PlayingMenuItem['id']) => void;
}

/**
 * Single full-screen view that owns every "a game is in progress" display.
 * Sub-display is driven by `phase`:
 *  - `launching` shows the launching spinner;
 *  - `exiting` shows the closing spinner;
 *  - `playing` shows either the "press Guide" hint or the in-game menu.
 *
 * The actual exit-confirmation and idle-prompt dialogs are layered on top of
 * this view by `App.tsx` (they're modal dialogs, not in-view content).
 */
export default function PlayingView(props: Props) {
  const titleText = () => props.game?.title ?? t('game.fallbackTitle');

  return (
    <div class={s.overlay}>
      <Switch>
        <Match when={props.phase === 'launching'}>
          <div class={s.phaseContent}>
            <Title game={props.game} />
            <div class={s.phaseLine}>{t('game.launching', { title: titleText() })}</div>
            <Dots />
          </div>
        </Match>
        <Match when={props.phase === 'exiting'}>
          <div class={s.phaseContent}>
            <div class={s.phaseLine}>{t('game.closing', { title: titleText() })}</div>
            <Dots />
          </div>
        </Match>
        <Match when={props.menuActive}>
          <InGameMenu
            game={props.game}
            started={props.started}
            player={props.player}
            sessionSecs={props.sessionSecs}
            stationSecs={props.stationSecs}
            items={props.menuItems}
            selectedIndex={props.selectedMenuIndex}
            config={props.menuConfig}
            helpHtml={props.helpHtml}
            generalHelpHtml={props.generalHelpHtml}
            onItem={props.onMenuItemClicked}
          />
        </Match>
        <Match when={props.phase === 'playing'}>
          <div class={s.island}>
            <div class={s.label}>{t('game.currentlyPlaying')}</div>
            <Title game={props.game} large />
            <div class={s.playtime}>
              {t('playing.session')}: {formatDuration(props.sessionSecs)}
            </div>
            <div class={s.guideHint}>
              <img class={s.guideIcon} src={imgGuide} alt={t('controls.guideAlt')} />
              {t('game.pressGuideToOpenMenu')}
            </div>
          </div>
        </Match>
      </Switch>
    </div>
  );
}

const Dots: Component = () => (
  <div class={s.dots}>
    <span />
    <span />
    <span />
  </div>
);

interface TitleProps {
  game: Game | null;
  large?: boolean;
}

const Title: Component<TitleProps> = (props) => (
  <div class={s.titleBlock}>
    <Show when={props.game?.logoUrl}>
      {(logo) => <img class={s.logo} src={logo()} alt={props.game?.title ?? ''} />}
    </Show>
    <div class={s.title} classList={{ [s.titleLarge]: props.large }}>
      {t('playing.playingTitle', {
        title: props.game?.title ?? t('game.fallbackTitle'),
      })}
    </div>
  </div>
);
