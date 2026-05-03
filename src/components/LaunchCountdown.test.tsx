// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-29 - LaunchCountdown. A modal that fires `onLaunch` once after
// `delaySecs`, exposes a cancel button (`onCancel`), and clears its timer on
// unmount.

import { fireEvent, render } from '@solidjs/testing-library';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { t } from '../i18n';
import type { Game } from '../types';
import LaunchCountdown from './LaunchCountdown';

const game: Game = {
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
};

afterEach(() => vi.useRealTimers());

describe('LaunchCountdown', () => {
  it('renders the launching dialog for the game', () => {
    const { getByRole } = render(() => (
      <LaunchCountdown game={game} delaySecs={5} onLaunch={() => {}} onCancel={() => {}} />
    ));
    const dialog = getByRole('dialog');
    expect(dialog).toHaveAttribute('aria-label', t('game.launching', { title: 'Celeste' }));
  });

  it('shows the cover of the game being launched, when it has one', () => {
    const withCover = render(() => (
      <LaunchCountdown
        game={{ ...game, coverUrl: 'game-asset://games/celeste/cover.jpg' }}
        delaySecs={5}
        onLaunch={() => {}}
        onCancel={() => {}}
      />
    ));
    expect(withCover.container.querySelector('img[src$="cover.jpg"]')).not.toBeNull();
    withCover.unmount();

    const without = render(() => (
      <LaunchCountdown
        game={{ ...game, coverUrl: null }}
        delaySecs={5}
        onLaunch={() => {}}
        onCancel={() => {}}
      />
    ));
    expect(without.container.querySelector('img[src$="cover.jpg"]')).toBeNull();
  });

  it('fires onLaunch exactly once after the delay elapses', () => {
    vi.useFakeTimers();
    const onLaunch = vi.fn();
    render(() => (
      <LaunchCountdown game={game} delaySecs={3} onLaunch={onLaunch} onCancel={() => {}} />
    ));

    vi.advanceTimersByTime(2_900);
    expect(onLaunch).not.toHaveBeenCalled();

    vi.advanceTimersByTime(200); // cross the 3s boundary
    expect(onLaunch).toHaveBeenCalledTimes(1);

    // Keep ticking - the guard must prevent a second launch.
    vi.advanceTimersByTime(5_000);
    expect(onLaunch).toHaveBeenCalledTimes(1);
  });

  it('does not launch early when the wall clock jumps forward', () => {
    vi.useFakeTimers();
    const onLaunch = vi.fn();
    render(() => (
      <LaunchCountdown game={game} delaySecs={5} onLaunch={onLaunch} onCancel={() => {}} />
    ));

    vi.advanceTimersByTime(1_000);
    vi.setSystemTime(Date.now() + 3_600_000);
    vi.advanceTimersByTime(1_000);

    expect(onLaunch).not.toHaveBeenCalled();
  });

  it('invokes onCancel when the cancel control is clicked', () => {
    const onCancel = vi.fn();
    const { getByRole } = render(() => (
      <LaunchCountdown game={game} delaySecs={5} onLaunch={() => {}} onCancel={onCancel} />
    ));
    fireEvent.click(getByRole('button'));
    expect(onCancel).toHaveBeenCalledTimes(1);
  });

  it('does not fire onLaunch after unmount', () => {
    vi.useFakeTimers();
    const onLaunch = vi.fn();
    const { unmount } = render(() => (
      <LaunchCountdown game={game} delaySecs={2} onLaunch={onLaunch} onCancel={() => {}} />
    ));
    unmount();
    vi.advanceTimersByTime(5_000);
    expect(onLaunch).not.toHaveBeenCalled();
  });

  it('names the chosen launch option when one is given', () => {
    const { getByText, queryByText, unmount } = render(() => (
      <LaunchCountdown
        game={game}
        optionLabel="Versus"
        delaySecs={5}
        onLaunch={() => {}}
        onCancel={() => {}}
      />
    ));
    expect(getByText('Versus')).toBeInTheDocument();
    unmount();
    render(() => (
      <LaunchCountdown game={game} delaySecs={5} onLaunch={() => {}} onCancel={() => {}} />
    ));
    expect(queryByText('Versus')).toBeNull();
  });
});
