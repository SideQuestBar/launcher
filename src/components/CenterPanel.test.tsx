// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-27 - CenterPanel. The info panel for the currently-selected game:
// title/logo, release/country/players meta, optional playtime + tags, the
// scrollable description (driven by the panel_input event channel), and the
// developer credit.

import { afterEach, describe, expect, it, vi } from 'vitest';
import { t } from '../i18n';
import { dispatchPanelInput } from '../panelEvents';
import { launchOption, renderWithStore } from '../test-utils';
import { type Category, DEFAULT_UI_CONFIG, type Game } from '../types';
import CenterPanel from './CenterPanel';

const game = (over: Partial<Game> = {}): Game => ({
  id: 'celeste',
  title: 'Celeste',
  developer: 'Maddy Makes Games',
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
  description: ['A mountain to climb.'],
  ...over,
});

const cats: Category[] = [{ id: 'arcade', label: 'Arcade', gameIds: ['celeste'] }];

afterEach(() => vi.restoreAllMocks());

describe('CenterPanel', () => {
  it('renders nothing when no game is selected', () => {
    const { container } = renderWithStore(() => <CenterPanel />);
    expect(container.querySelector('main')?.children).toHaveLength(0);
  });

  it('renders the selected game title, meta and developer credit', () => {
    const { getByText } = renderWithStore(
      () => <CenterPanel />,
      (a) => a.setData([game()], cats),
    );
    expect(getByText('Celeste')).toBeInTheDocument();
    expect(getByText('2018')).toBeInTheDocument();
    expect(getByText('1')).toBeInTheDocument();
    expect(
      getByText(t('game.developedBy', { developer: 'Maddy Makes Games' })),
    ).toBeInTheDocument();
    expect(getByText('A mountain to climb.')).toBeInTheDocument();
  });

  it('prefers the logo image over the title text when a logo is set', () => {
    const { container, queryByText } = renderWithStore(
      () => <CenterPanel />,
      (a) => a.setData([game({ logoUrl: 'game-asset://celeste/logo.png' })], cats),
    );
    const logo = container.querySelector('img[alt="Celeste"]');
    expect(logo).toHaveAttribute('src', 'game-asset://celeste/logo.png');
    // The plain title text node is not rendered when a logo exists.
    expect(queryByText('Celeste')).toBeNull();
  });

  it('draws a QR code only for a link that fits in one', () => {
    const shop = (qrUrl: string) =>
      renderWithStore(
        () => <CenterPanel />,
        (a) => a.setData([game({ qrUrl, qrLabel: 'Shop' })], cats),
      );
    const link = 'https://x.invalid/';
    const longest = shop(link + 'a'.repeat(2953 - link.length));
    expect(longest.getByText('Shop')).toBeInTheDocument();
    longest.unmount();
    // 2,954 bytes; 1,000 characters of three bytes each.
    for (const rest of ['a'.repeat(2954 - link.length), '游'.repeat(1000)]) {
      const tooLong = shop(link + rest);
      expect(tooLong.getByText('Celeste')).toBeInTheDocument();
      expect(tooLong.queryByText('Shop')).toBeNull();
      tooLong.unmount();
    }
  });

  it('shows the publisher credit when a publisher is set', () => {
    const { getByText } = renderWithStore(
      () => <CenterPanel />,
      (a) => a.setData([game({ publisher: 'Maddy Publishing' })], cats),
    );
    expect(
      getByText(
        t('game.developedByPublished', {
          developer: 'Maddy Makes Games',
          publisher: 'Maddy Publishing',
        }),
      ),
    ).toBeInTheDocument();
  });

  it('marks a game with saved progression only where players can sign in', () => {
    const render = (savedProgress: boolean, personalSaves: boolean) =>
      renderWithStore(
        () => <CenterPanel />,
        (a) => {
          a.setData([game({ savedProgress })], cats);
          a.setPlayer({ enabled: true, personalSaves });
        },
      );
    expect(render(true, true).getByTestId('saved-progress')).toHaveTextContent(
      t('game.savedProgress'),
    );
    for (const [saved, cloud] of [
      [false, true],
      [true, false],
    ] as const) {
      const { container } = render(saved, cloud);
      expect(container.querySelector('[data-testid="saved-progress"]')).toBeNull();
    }
  });

  it('says when the player last saved the game', () => {
    const { getByTestId } = renderWithStore(
      () => <CenterPanel />,
      (a) => {
        a.setData([game({ savedProgress: true })], cats);
        a.setPlayer({
          enabled: true,
          personalSaves: true,
          info: { id: 'u1', name: 'Ada', image: null },
          saves: [{ game: 'celeste', updatedAt: '2026-10-24T12:00:00.000Z' }],
        });
      },
    );
    expect(getByTestId('saved-progress')).toHaveTextContent('Oct 24, 2026');
  });

  it('describes the only way to start a game, which no picker would', () => {
    const challenge = launchOption({ label: 'Alcatraz', description: 'Highest score wins.' });
    const render = (over: Partial<Game>, shownOptions?: Category['shownOptions']) =>
      renderWithStore(
        () => <CenterPanel />,
        (a) => a.setData([game(over)], [{ ...cats[0], shownOptions }]),
      );
    const alone = render({ launchOptions: [challenge] });
    expect(alone.getByTestId('only-option')).toHaveTextContent('AlcatrazHighest score wins.');
    // Before what the game itself is about.
    expect(alone.getByText('A mountain to climb.')).toBeInTheDocument();
    alone.unmount();

    const both = { launchOptions: [launchOption({ label: 'Play' }), challenge] };
    const picker = render(both);
    expect(picker.queryByTestId('only-option')).toBeNull();
    picker.unmount();
    // A tab that only offers the challenge.
    const tab = render(both, { celeste: [1] });
    expect(tab.getByTestId('only-option')).toHaveTextContent('Highest score wins.');
    tab.unmount();

    const plain = render({});
    expect(plain.queryByTestId('only-option')).toBeNull();
  });

  it('renders tags when present', () => {
    const { getByText } = renderWithStore(
      () => <CenterPanel />,
      (a) => a.setData([game({ tags: ['Platformer', 'Hard'] })], cats),
    );
    expect(getByText('Platformer')).toBeInTheDocument();
    expect(getByText('Hard')).toBeInTheDocument();
  });

  it('shows the playtime label only when tracking is enabled', () => {
    const { getByText, queryByText, actions } = renderWithStore(
      () => <CenterPanel />,
      (a) => {
        a.setData([game()], cats);
        a.setPlaytimes({ celeste: 600 }); // 10 minutes
      },
    );
    // Tracking off by default → no playtime chunk.
    expect(queryByText(t('game.playtimeMinutes', { minutes: '10' }))).toBeNull();

    actions.setUiConfig({ ...DEFAULT_UI_CONFIG, enablePlaytimeTracking: true });
    expect(getByText(t('game.playtimeMinutes', { minutes: '10' }))).toBeInTheDocument();
  });

  it('scrolls the description in response to panel_input events', () => {
    const scrollBy = vi
      .spyOn(HTMLElement.prototype, 'scrollBy')
      .mockImplementation(() => undefined);
    renderWithStore(
      () => <CenterPanel />,
      (a) => a.setData([game({ description: ['Para one', 'Para two'] })], cats),
    );

    dispatchPanelInput('scroll_down');
    expect(scrollBy).toHaveBeenCalledWith({ top: 64, behavior: 'smooth' });

    dispatchPanelInput('scroll_up');
    expect(scrollBy).toHaveBeenCalledWith({ top: -64, behavior: 'smooth' });
  });
});
