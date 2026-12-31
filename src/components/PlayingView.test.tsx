// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-34 - PlayingView. The single "a game is in progress" surface,
// switched by `phase` and whether the in-game menu is open.

import { render } from '@solidjs/testing-library';
import { describe, expect, it } from 'vitest';
import { t } from '../i18n';
import { makeGame } from '../test-utils';
import { DEFAULT_PLAYER_STATE, DEFAULT_UI_CONFIG } from '../types';
import { buildMenuItems } from './InGameMenu';
import PlayingView from './PlayingView';

const baseProps = {
  phase: 'playing' as const,
  game: makeGame({ id: 'celeste', title: 'Celeste' }),
  started: null,
  player: DEFAULT_PLAYER_STATE,
  stationSecs: 0,
  sessionSecs: 120,
  menuActive: false,
  menuItems: buildMenuItems({ showRestart: false, showSettings: true }),
  selectedMenuIndex: 0,
  menuConfig: DEFAULT_UI_CONFIG.inGameMenu,
  helpHtml: '',
  generalHelpHtml: '',
  onMenuItemClicked: () => {},
};

describe('PlayingView', () => {
  it('renders the launching line in the launching phase', () => {
    const { getByText } = render(() => <PlayingView {...baseProps} phase="launching" />);
    expect(getByText(t('game.launching', { title: 'Celeste' }))).toBeInTheDocument();
  });

  it('renders the closing line in the exiting phase, over an open menu', () => {
    const { getByText, queryByRole } = render(() => (
      <PlayingView {...baseProps} phase="exiting" menuActive />
    ));
    expect(getByText(t('game.closing', { title: 'Celeste' }))).toBeInTheDocument();
    expect(queryByRole('button')).toBeNull();
  });

  it('falls back to the generic title when no game is set', () => {
    const { getByText } = render(() => <PlayingView {...baseProps} phase="exiting" game={null} />);
    expect(getByText(t('game.closing', { title: t('game.fallbackTitle') }))).toBeInTheDocument();
  });

  it('shows what is played and the guide hint with the menu closed', () => {
    const { getByText, queryByRole } = render(() => <PlayingView {...baseProps} />);
    expect(getByText(t('game.currentlyPlaying'))).toBeInTheDocument();
    expect(getByText(t('game.pressGuideToOpenMenu'))).toBeInTheDocument();
    expect(getByText(`${t('playing.session')}: 2m`)).toBeInTheDocument();
    expect(queryByRole('button')).toBeNull();
  });

  it('shows the menu instead while it is open', () => {
    const { getByRole, queryByText } = render(() => <PlayingView {...baseProps} menuActive />);
    expect(getByRole('button', { name: t('playing.resumeGame') })).toBeInTheDocument();
    expect(queryByText(t('game.pressGuideToOpenMenu'))).toBeNull();
  });
});
