// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-26 - GameCarousel. Renders the category tab strip and the cover
// carousel for the selected category, and is fully suppressed in only-game
// mode / has its tabs suppressed when a category is locked.

import { fireEvent } from '@solidjs/testing-library';
import { describe, expect, it } from 'vitest';
import { renderWithStore } from '../test-utils';
import type { Category, Game } from '../types';
import GameCarousel from './GameCarousel';

const games = (): Game[] => [
  {
    id: 'celeste',
    title: 'Celeste',
    developer: 'Maddy',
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
    description: ['x'],
  },
  {
    id: 'pico',
    title: 'Pico Park',
    developer: 'TecoGamePixel',
    players: '2',
    country: ['JP'],
    releaseDate: '2021',
    screenshotUrls: [],
    launchOptions: [
      {
        label: null,
        description: null,
        imageUrl: null,
        personalSave: false,
        type: 'steam',
        appId: 1,
      },
    ],
    controllerLayout: {},
    description: ['x'],
  },
  {
    id: 'hk',
    title: 'Hollow Knight',
    developer: 'Team Cherry',
    players: '1',
    country: ['AU'],
    releaseDate: '2017',
    screenshotUrls: [],
    launchOptions: [
      {
        label: null,
        description: null,
        imageUrl: null,
        personalSave: false,
        type: 'steam',
        appId: 367520,
      },
    ],
    controllerLayout: {},
    description: ['x'],
  },
];

const categories = (): Category[] => [
  { id: 'arcade', label: 'Arcade', gameIds: ['celeste', 'pico'] },
  { id: 'rpg', label: 'RPG', gameIds: ['hk'] },
];

describe('GameCarousel', () => {
  it('renders a tab per category and a cover per game in the selected category', () => {
    const { getByRole, getAllByRole } = renderWithStore(
      () => <GameCarousel />,
      (a) => a.setData(games(), categories()),
    );
    expect(getByRole('button', { name: 'Arcade' })).toBeInTheDocument();
    expect(getByRole('button', { name: 'RPG' })).toBeInTheDocument();
    // selectedCategory is 'arcade' (first sorted), which has two games.
    expect(getByRole('button', { name: 'Celeste' })).toBeInTheDocument();
    expect(getByRole('button', { name: 'Pico Park' })).toBeInTheDocument();
    // Total buttons: 2 tabs + 2 covers.
    expect(getAllByRole('button')).toHaveLength(4);
  });

  // Full-size covers decoded while a tile scrolls in drop frames.
  it('shows a tile-sized copy of a package cover', () => {
    const withCover = games().map((g) =>
      g.id === 'celeste' ? { ...g, coverUrl: 'game-asset://games/celeste/cover.jpg' } : g,
    );
    const { getByRole } = renderWithStore(
      () => <GameCarousel />,
      (a) => a.setData(withCover, categories()),
    );
    const src = (name: string) =>
      getByRole('button', { name }).querySelector('img')?.getAttribute('src');
    expect(src('Celeste')).toBe('game-asset://games/celeste/cover.jpg?thumb=512');
    expect(src('Pico Park')).toBe('/default-cover.png');
  });

  it('marks the selected category tab as pressed', () => {
    const { getByRole } = renderWithStore(
      () => <GameCarousel />,
      (a) => a.setData(games(), categories()),
    );
    expect(getByRole('button', { name: 'Arcade' })).toHaveAttribute('aria-pressed', 'true');
    expect(getByRole('button', { name: 'RPG' })).toHaveAttribute('aria-pressed', 'false');
  });

  it('clicking a category tab switches the selection', () => {
    const { getByRole, state } = renderWithStore(
      () => <GameCarousel />,
      (a) => a.setData(games(), categories()),
    );
    fireEvent.click(getByRole('button', { name: 'RPG' }));
    expect(state.selectedCategoryId).toBe('rpg');
    expect(getByRole('button', { name: 'Hollow Knight' })).toBeInTheDocument();
  });

  it('clicking a cover sets the selected game index', () => {
    const { getByRole, state } = renderWithStore(
      () => <GameCarousel />,
      (a) => a.setData(games(), categories()),
    );
    fireEvent.click(getByRole('button', { name: 'Pico Park' }));
    expect(state.selectedGameIndex).toBe(1);
  });

  it('is fully suppressed in only-game mode', () => {
    const { container } = renderWithStore(
      () => <GameCarousel />,
      (a) => {
        a.setData(games(), categories());
        a.setOnlyGameId('celeste');
      },
    );
    expect(container.querySelector('section')).toBeNull();
  });

  it('draws LB / RB next to the tabs they cycle', () => {
    const { getByAltText } = renderWithStore(
      () => <GameCarousel />,
      (a) => a.setData(games(), categories()),
    );
    expect(getByAltText('LB')).toBeInTheDocument();
    expect(getByAltText('RB')).toBeInTheDocument();
  });

  it('leaves LB / RB out when there is nothing to cycle through', () => {
    const single = renderWithStore(
      () => <GameCarousel />,
      (a) => a.setData(games(), categories().slice(0, 1)),
    );
    expect(single.getByRole('button', { name: 'Arcade' })).toBeInTheDocument();
    expect(single.queryByAltText('LB')).toBeNull();
    expect(single.queryByAltText('RB')).toBeNull();
    single.unmount();

    const locked = renderWithStore(
      () => <GameCarousel />,
      (a) => {
        a.setData(games(), categories());
        a.setLockedCategoryId('rpg');
      },
    );
    expect(locked.queryByAltText('LB')).toBeNull();
    expect(locked.queryByAltText('RB')).toBeNull();
  });

  it('hides the category tabs but keeps the carousel when a category is locked', () => {
    const { container, queryByRole } = renderWithStore(
      () => <GameCarousel />,
      (a) => {
        a.setData(games(), categories());
        a.setLockedCategoryId('rpg');
      },
    );
    expect(queryByRole('button', { name: 'Arcade' })).toBeNull();
    expect(queryByRole('button', { name: 'RPG' })).toBeNull();
    // The carousel section itself still renders the locked category's game.
    expect(container.querySelector('section')).not.toBeNull();
    expect(queryByRole('button', { name: 'Hollow Knight' })).toBeInTheDocument();
  });
});
