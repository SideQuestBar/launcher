// SPDX-License-Identifier: GPL-3.0-or-later
// LaunchOptionsPicker - secondary carousel of a multi-option game's launch
// options. Input is routed by dispatchAction; the component renders the
// focused tile, its description, and launches on click/tap.

import { fireEvent, render } from '@solidjs/testing-library';
import { describe, expect, it, vi } from 'vitest';
import { t } from '../i18n';
import { launchTiles } from '../lib/launchTiles';
import { launchOption, makeGame } from '../test-utils';
import { DEFAULT_PLAYER_STATE, type Game, type PlayerSave, type PlayerUiState } from '../types';
import LaunchOptionsPicker from './LaunchOptionsPicker';

const game = () =>
  makeGame({
    id: 'tf',
    title: 'TowerFall',
    coverUrl: 'game-asset://games/tf/cover.jpg',
    launchOptions: [
      launchOption({
        label: 'Versus',
        description: 'Up to four archers.',
        imageUrl: 'game-asset://games/tf/launch/1.jpg',
      }),
      launchOption({ label: 'Quest' }),
      launchOption(),
    ],
  });

const guest: PlayerUiState = { ...DEFAULT_PLAYER_STATE, personalSaves: true };

const Picker = (props: {
  game: Game;
  player?: PlayerUiState;
  selectedIndex?: number;
  onLaunch?: (index: number) => void;
}) => (
  <LaunchOptionsPicker
    game={props.game}
    tiles={launchTiles(props.game, props.player ?? guest)}
    selectedIndex={props.selectedIndex ?? 0}
    onLaunch={props.onLaunch ?? (() => {})}
  />
);

const ps2 = () =>
  makeGame({
    id: 'ico',
    title: 'ICO',
    launchOptions: [
      launchOption({ label: 'Play', type: 'pcsx2', isoPath: '/g/ico.iso' }),
      launchOption({
        label: 'My saves',
        description: 'Your own memory cards.',
        type: 'pcsx2',
        isoPath: '/g/ico.iso',
        personalSave: true,
      }),
    ],
  });

describe('LaunchOptionsPicker', () => {
  it('names the ways to start a game and says what becomes of the progress', () => {
    const starts = makeGame({
      id: 'neon',
      launchOptions: [
        launchOption({ save: 'own' }),
        launchOption({ save: 'new' }),
        launchOption({ save: 'shared' }),
        launchOption({ save: 'preset', label: '100 %' }),
      ],
    });
    const { getByText, unmount } = render(() => <Picker game={starts} selectedIndex={1} />);
    for (const name of [
      t('launchOptions.own'),
      t('launchOptions.new'),
      t('launchOptions.shared'),
      '100 %',
      t('launchOptions.newGuestHint'),
    ])
      expect(getByText(name)).toBeInTheDocument();
    unmount();
    const own = render(() => <Picker game={starts} />);
    expect(own.getByText(t('launchOptions.signInForSaves'))).toBeInTheDocument();
  });

  it('says a common save is kept for the next player', () => {
    const common = makeGame({
      id: 'neon',
      launchOptions: [
        launchOption({ save: 'preset', label: '100 %' }),
        launchOption({ save: 'common', label: 'Chapter 3' }),
      ],
    });
    const { getByText } = render(() => <Picker game={common} selectedIndex={1} />);
    expect(getByText(t('launchOptions.commonHint'))).toBeInTheDocument();
  });

  it('renders one tile per option with the fallback label for unnamed ones', () => {
    const { getByRole } = render(() => <Picker game={game()} />);
    expect(getByRole('button', { name: 'Versus' })).toBeInTheDocument();
    expect(getByRole('button', { name: 'Quest' })).toBeInTheDocument();
    expect(
      getByRole('button', { name: t('launchOptions.optionFallback', { n: '3' }) }),
    ).toBeInTheDocument();
  });

  it('uses a tile-sized copy of the launch image, falling back to the cover', () => {
    const { container } = render(() => <Picker game={game()} />);
    const srcs = [...container.querySelectorAll('img')].map((i) => i.getAttribute('src'));
    expect(srcs).toEqual([
      'game-asset://games/tf/launch/1.jpg?thumb=512',
      'game-asset://games/tf/cover.jpg?thumb=512',
      'game-asset://games/tf/cover.jpg?thumb=512',
    ]);
  });

  it('marks the focused tile and shows its description', () => {
    const { getByRole, getByText, queryByText, container } = render(() => <Picker game={game()} />);
    expect(getByRole('button', { name: 'Versus' })).toHaveAttribute('aria-current', 'true');
    expect(getByText('Up to four archers.')).toBeInTheDocument();
    expect(queryByText('Quest', { selector: 'p' })).toBeNull();
    expect(container.textContent).toContain('TowerFall');
  });

  it('launches the clicked option', () => {
    const onLaunch = vi.fn();
    const { getByRole } = render(() => <Picker game={game()} onLaunch={onLaunch} />);
    fireEvent.click(getByRole('button', { name: 'Quest' }));
    expect(onLaunch).toHaveBeenCalledWith(1);
  });

  it('shows a sign-in tile for a personal-save option a guest has nothing else to start', () => {
    const only = { ...ps2(), launchOptions: [ps2().launchOptions[1]] };
    const { getByRole, getByText } = render(() => <Picker game={only} selectedIndex={0} />);
    expect(getByRole('button', { name: 'My saves' })).toHaveAttribute('aria-current', 'true');
    expect(getByText(t('launchOptions.signInForSaves'))).toBeInTheDocument();
  });

  it("shows the signed-in player's one save first, and when it was saved", () => {
    const player = (saves: PlayerSave[]): PlayerUiState => ({
      ...guest,
      info: { id: 'u1', name: 'Ada', image: null },
      saves,
    });
    const onLaunch = vi.fn();
    const empty = render(() => <Picker game={ps2()} player={player([])} onLaunch={onLaunch} />);
    let tiles = empty.getAllByRole('button');
    expect(tiles.map((tile) => tile.textContent)).toEqual([
      expect.stringContaining(`My saves${t('launchOptions.noSave')}`),
      expect.stringContaining('Play'),
    ]);
    // The launcher's own words, whatever the manifest says about it.
    expect(empty.getByText(t('launchOptions.ownHint'))).toBeInTheDocument();
    expect(empty.queryByText('Your own memory cards.')).toBeNull();
    fireEvent.click(tiles[0]);
    expect(onLaunch).toHaveBeenCalledWith(0);
    empty.unmount();

    const saved = player([
      { game: 'other', updatedAt: null },
      { game: 'ico', updatedAt: '2026-10-24T21:00:00.000Z' },
    ]);
    tiles = render(() => <Picker game={ps2()} player={saved} />).getAllByRole('button');
    expect(tiles[0].textContent).toContain('2026');
    expect(tiles[1].textContent).not.toContain('2026');
  });
});
