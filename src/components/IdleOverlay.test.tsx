// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-32 - IdleOverlay. The idle slideshow. Builds a shuffled order of
// games that actually have image screenshots, shows one slide at a time,
// advances on a timer, and reports the on-screen game via onSlideChange /
// onDismiss. Math.random is pinned so the shuffle is deterministic.

import { fireEvent, render } from '@solidjs/testing-library';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { t } from '../i18n';
import type { Category, Game } from '../types';
import IdleOverlay from './IdleOverlay';

const cats: Category[] = [{ id: 'arcade', label: 'Arcade', gameIds: ['celeste', 'pico'] }];

const game = (id: string, screenshotUrls: string[]): Game => ({
  id,
  title: id.toUpperCase(),
  developer: 'Dev',
  players: '1',
  country: ['CA'],
  releaseDate: '2018',
  screenshotUrls,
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
  description: ['Climb a mountain.'],
});

beforeEach(() => {
  // Deterministic shuffle + screenshot pick.
  vi.spyOn(Math, 'random').mockReturnValue(0);
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe('IdleOverlay', () => {
  it('shows the empty state when no game has screenshots', () => {
    const onSlideChange = vi.fn();
    const { getByText } = render(() => (
      <IdleOverlay
        games={[game('celeste', [])]}
        categories={cats}
        slideDurationSecs={30}
        startDelaySecs={0}
        bottomLabel=""
        onDismiss={() => {}}
        onSlideChange={onSlideChange}
      />
    ));
    expect(getByText(t('idle.noGames'))).toBeInTheDocument();
    expect(onSlideChange).toHaveBeenCalledWith(null, null);
  });

  it('renders a slide for an eligible game and reports it via onSlideChange', () => {
    const onSlideChange = vi.fn();
    const { getByText, getByRole } = render(() => (
      <IdleOverlay
        games={[game('celeste', ['a.jpg'])]}
        categories={cats}
        slideDurationSecs={30}
        startDelaySecs={0}
        bottomLabel=""
        onDismiss={() => {}}
        onSlideChange={onSlideChange}
      />
    ));
    expect(getByRole('heading', { name: 'CELESTE' })).toBeInTheDocument();
    expect(getByText('Arcade')).toBeInTheDocument();
    expect(getByText('Climb a mountain.')).toBeInTheDocument();
    expect(onSlideChange).toHaveBeenLastCalledWith('celeste', 'a.jpg');
  });

  it('passes the current game id back on dismiss', () => {
    const onDismiss = vi.fn();
    const { getByRole } = render(() => (
      <IdleOverlay
        games={[game('celeste', ['a.jpg'])]}
        categories={cats}
        slideDurationSecs={30}
        startDelaySecs={0}
        bottomLabel=""
        onDismiss={onDismiss}
      />
    ));
    fireEvent.click(getByRole('button'));
    expect(onDismiss).toHaveBeenCalledWith('celeste');
  });

  it('renders the bottom label when non-empty', () => {
    const { queryByText } = render(() => (
      <IdleOverlay
        games={[game('celeste', ['a.jpg'])]}
        categories={cats}
        slideDurationSecs={30}
        startDelaySecs={0}
        bottomLabel="Insert coin"
        onDismiss={() => {}}
      />
    ));
    expect(queryByText('Insert coin')).toBeInTheDocument();
  });

  it('hides the bottom label when blank', () => {
    const { container } = render(() => (
      <IdleOverlay
        games={[game('celeste', ['a.jpg'])]}
        categories={cats}
        slideDurationSecs={30}
        startDelaySecs={0}
        bottomLabel="   "
        onDismiss={() => {}}
      />
    ));
    expect(container.textContent).not.toContain('   ');
    // The aria-live bottom-label node is absent for a blank label.
    expect(container.querySelector('[aria-live="polite"]')).toBeNull();
  });

  it('advances to the next slide after the slide duration', () => {
    vi.useFakeTimers();
    const onSlideChange = vi.fn();
    render(() => (
      <IdleOverlay
        games={[game('celeste', ['a.jpg']), game('pico', ['b.jpg'])]}
        categories={cats}
        slideDurationSecs={5}
        startDelaySecs={0}
        bottomLabel=""
        onDismiss={() => {}}
        onSlideChange={onSlideChange}
      />
    ));
    const firstCalls = onSlideChange.mock.calls.length;
    vi.advanceTimersByTime(5_100);
    // A new slide was pushed through onSlideChange after the timer fired.
    expect(onSlideChange.mock.calls.length).toBeGreaterThan(firstCalls);
  });
});
