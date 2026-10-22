// SPDX-License-Identifier: GPL-3.0-or-later
// LaunchOptionsPicker - secondary carousel of a multi-option game's launch
// options. Input is routed by dispatchAction; the component renders the
// focused tile, its description, and launches on click/tap.

import { fireEvent, render } from '@solidjs/testing-library';
import { describe, expect, it, vi } from 'vitest';
import { t } from '../i18n';
import { launchOption, makeGame } from '../test-utils';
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

describe('LaunchOptionsPicker', () => {
  it('renders one tile per option with the fallback label for unnamed ones', () => {
    const { getByRole } = render(() => (
      <LaunchOptionsPicker game={game()} selectedIndex={0} onLaunch={() => {}} />
    ));
    expect(getByRole('button', { name: 'Versus' })).toBeInTheDocument();
    expect(getByRole('button', { name: 'Quest' })).toBeInTheDocument();
    expect(
      getByRole('button', { name: t('launchOptions.optionFallback', { n: '3' }) }),
    ).toBeInTheDocument();
  });

  it('uses the launch image, falling back to the cover', () => {
    const { container } = render(() => (
      <LaunchOptionsPicker game={game()} selectedIndex={0} onLaunch={() => {}} />
    ));
    const srcs = [...container.querySelectorAll('img')].map((i) => i.getAttribute('src'));
    expect(srcs).toEqual([
      'game-asset://games/tf/launch/1.jpg',
      'game-asset://games/tf/cover.jpg',
      'game-asset://games/tf/cover.jpg',
    ]);
  });

  it('marks the focused tile and shows its description', () => {
    const { getByRole, getByText, queryByText, container } = render(() => (
      <LaunchOptionsPicker game={game()} selectedIndex={0} onLaunch={() => {}} />
    ));
    expect(getByRole('button', { name: 'Versus' })).toHaveAttribute('aria-current', 'true');
    expect(getByText('Up to four archers.')).toBeInTheDocument();
    expect(queryByText('Quest', { selector: 'p' })).toBeNull();
    expect(container.textContent).toContain('TowerFall');
  });

  it('launches the clicked option', () => {
    const onLaunch = vi.fn();
    const { getByRole } = render(() => (
      <LaunchOptionsPicker game={game()} selectedIndex={0} onLaunch={onLaunch} />
    ));
    fireEvent.click(getByRole('button', { name: 'Quest' }));
    expect(onLaunch).toHaveBeenCalledWith(1);
  });
});
