// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-34 - PlayingView + buildMenuItems. The single "a game is in progress"
// surface, switched by `phase` and the in-game-menu/subview props. Resume is
// always first and Exit always last; the middle entries are config-gated.

import { fireEvent, render } from '@solidjs/testing-library';
import { describe, expect, it, vi } from 'vitest';
import { t } from '../i18n';
import { dispatchPlayingSubViewInput } from '../playingViewEvents';
import type { Game } from '../types';
import PlayingView, { buildMenuItems, type PlayingMenuVisibility } from './PlayingView';

const game: Game = {
  id: 'celeste',
  title: 'Celeste',
  developer: 'Maddy',
  publisher: 'Maddy Pub',
  players: '1',
  country: ['CA'],
  releaseDate: '2018',
  screenshotUrls: [],
  launchOptions: [
    {
      label: null,
      description: null,
      imageUrl: null,
      personalSave: false,
      type: 'steam',
      appId: 504230,
    },
  ],
  controllerLayout: {},
  description: ['A mountain.'],
};

const allVisible: PlayingMenuVisibility = {
  showRestart: false,
  showSettings: true,
  showHelp: true,
  showAboutGame: true,
};

const baseProps = {
  phase: 'playing' as const,
  game,
  totalPlaytimeSecs: 0,
  sessionPlaytimeSecs: 0,
  menuActive: false,
  selectedMenuIndex: 0,
  subView: null,
  helpHtml: '',
  generalHelpHtml: '',
  menuVisibility: allVisible,
  onMenuItemClicked: () => {},
  onBackFromSubView: () => {},
};

describe('buildMenuItems', () => {
  it('always starts with Resume and ends with a danger Exit', () => {
    const items = buildMenuItems(allVisible);
    expect(items[0].id).toBe('resume');
    expect(items[items.length - 1].id).toBe('exit');
    expect(items[items.length - 1].danger).toBe(true);
  });

  it('includes settings/help/about when all flags are on', () => {
    expect(buildMenuItems(allVisible).map((i) => i.id)).toEqual([
      'resume',
      'settings',
      'help',
      'about',
      'exit',
    ]);
  });

  it('drops the config-gated entries when flags are off', () => {
    expect(
      buildMenuItems({
        showRestart: false,
        showSettings: false,
        showHelp: false,
        showAboutGame: false,
      }).map((i) => i.id),
    ).toEqual(['resume', 'exit']);
  });

  it('offers a restart right after Resume for a restartable launch option', () => {
    const ids = buildMenuItems({ ...allVisible, showRestart: true }).map((i) => i.id);
    expect(ids).toEqual(['resume', 'restart', 'settings', 'help', 'about', 'exit']);
  });
});

describe('PlayingView - phases', () => {
  it('renders the launching line in the launching phase', () => {
    const { getByText } = render(() => <PlayingView {...baseProps} phase="launching" />);
    expect(getByText(t('game.launching', { title: 'Celeste' }))).toBeInTheDocument();
  });

  it('renders the closing line in the exiting phase', () => {
    const { getByText } = render(() => <PlayingView {...baseProps} phase="exiting" />);
    expect(getByText(t('game.closing', { title: 'Celeste' }))).toBeInTheDocument();
  });

  it('falls back to the generic title when no game is set', () => {
    const { getByText } = render(() => <PlayingView {...baseProps} phase="exiting" game={null} />);
    expect(getByText(t('game.closing', { title: t('game.fallbackTitle') }))).toBeInTheDocument();
  });
});

describe('PlayingView - playing phase', () => {
  it('shows the "currently playing" header and the guide hint with the menu closed', () => {
    const { getByText } = render(() => <PlayingView {...baseProps} />);
    expect(getByText(t('game.currentlyPlaying'))).toBeInTheDocument();
    expect(getByText(t('game.pressGuideToOpenMenu'))).toBeInTheDocument();
  });

  it('renders playtime labels only when positive', () => {
    const { queryByText, unmount } = render(() => <PlayingView {...baseProps} />);
    expect(queryByText(/^Total:/)).toBeNull();
    unmount();

    const r = render(() => (
      <PlayingView {...baseProps} totalPlaytimeSecs={3661} sessionPlaytimeSecs={120} />
    ));
    expect(r.getByText(/Total:/)).toBeInTheDocument();
    expect(r.getByText(/This session:/)).toBeInTheDocument();
  });

  it('renders the menu items as buttons when the menu is active', () => {
    const { getByRole } = render(() => <PlayingView {...baseProps} menuActive={true} />);
    expect(getByRole('button', { name: new RegExp(t('playing.resumeGame')) })).toBeInTheDocument();
    expect(
      getByRole('button', { name: new RegExp(t('game.closeGameButton')) }),
    ).toBeInTheDocument();
  });

  it('fires onMenuItemClicked with the item id when a menu entry is clicked', () => {
    const onMenuItemClicked = vi.fn();
    const { getByRole } = render(() => (
      <PlayingView {...baseProps} menuActive={true} onMenuItemClicked={onMenuItemClicked} />
    ));
    fireEvent.click(getByRole('button', { name: new RegExp(t('playing.resumeGame')) }));
    expect(onMenuItemClicked).toHaveBeenCalledWith('resume');
  });

  it('highlights the selected menu index', () => {
    const { getByRole } = render(() => (
      <PlayingView {...baseProps} menuActive={true} selectedMenuIndex={1} />
    ));
    // Index 1 is Settings with the all-visible list.
    expect(getByRole('button', { name: new RegExp(t('menu.settings')) }).className).toMatch(
      /menuItemFocused/,
    );
  });
});

describe('PlayingView - subviews', () => {
  it('renders the help subview with rendered help html and a back button', () => {
    const onBackFromSubView = vi.fn();
    const { getByText, getByRole } = render(() => (
      <PlayingView
        {...baseProps}
        subView="help"
        helpHtml="<p>Per-game help</p>"
        generalHelpHtml="<p>General</p>"
        onBackFromSubView={onBackFromSubView}
      />
    ));
    expect(getByText('Per-game help')).toBeInTheDocument();
    // The back arrow is the only button in the subview.
    fireEvent.click(getByRole('button'));
    expect(onBackFromSubView).toHaveBeenCalledTimes(1);
  });

  it('falls back to general help when per-game help is blank', () => {
    const { getByText } = render(() => (
      <PlayingView
        {...baseProps}
        subView="help"
        helpHtml="   "
        generalHelpHtml="<p>General help</p>"
      />
    ));
    expect(getByText('General help')).toBeInTheDocument();
  });

  it('shows the description as the plain text it is', () => {
    const description = [
      'One ![x](https://tracker.invalid/a.png) <video src="https://tracker.invalid/v" autoplay>',
      'Two *stars* & 1 < 2.',
    ];
    const { container, getByText } = render(() => (
      <PlayingView {...baseProps} game={{ ...game, description }} subView="about-game" />
    ));
    for (const text of description) expect(getByText(text).tagName).toBe('P');
    expect(container.querySelector('[src*="tracker"]')).toBeNull();
  });

  it('renders the about-game subview from the game metadata', () => {
    const { getByText } = render(() => <PlayingView {...baseProps} subView="about-game" />);
    expect(getByText('Celeste')).toBeInTheDocument();
    expect(
      getByText(t('game.developedByPublished', { developer: 'Maddy', publisher: 'Maddy Pub' })),
    ).toBeInTheDocument();
  });

  it('scrolls the help subview in response to playing_subview_input', () => {
    const scrollBy = vi
      .spyOn(HTMLElement.prototype, 'scrollBy')
      .mockImplementation(() => undefined);
    render(() => <PlayingView {...baseProps} subView="help" generalHelpHtml="<p>Body</p>" />);
    dispatchPlayingSubViewInput('scroll_down');
    expect(scrollBy).toHaveBeenCalledWith({ top: 64, behavior: 'smooth' });
    scrollBy.mockRestore();
  });

  it('shows the controller layout with the game help, without the general help', () => {
    const { getByText, queryByText } = render(() => (
      <PlayingView
        {...baseProps}
        game={{ ...game, controllerLayout: { a: 'Jump' } }}
        subView="help"
        helpHtml="<p>Per-game help</p>"
        generalHelpHtml="<p>General</p>"
      />
    ));
    expect(getByText(t('help.controls'))).toBeInTheDocument();
    expect(getByText('Jump')).toBeInTheDocument();
    expect(getByText('Per-game help')).toBeInTheDocument();
    expect(queryByText('General')).toBeNull();
  });

  it('a controller layout alone suppresses the general-help fallback', () => {
    const { getByText, queryByText } = render(() => (
      <PlayingView
        {...baseProps}
        game={{ ...game, controllerLayout: { b: 'Dash' } }}
        subView="help"
        generalHelpHtml="<p>General</p>"
      />
    ));
    expect(getByText('Dash')).toBeInTheDocument();
    expect(queryByText('General')).toBeNull();
  });

  it('shows no controls section for a game without a layout', () => {
    const { queryByText } = render(() => (
      <PlayingView {...baseProps} subView="help" generalHelpHtml="<p>General</p>" />
    ));
    expect(queryByText(t('help.controls'))).toBeNull();
  });
});
