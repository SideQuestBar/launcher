// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-28 - MediaOverlay. Full-screen screenshot viewer for the selected
// game. Nav arrows + thumbnail strip only appear with more than one
// screenshot; the main image and active thumbnail track selectedScreenshotIndex.

import { describe, expect, it } from 'vitest';
import { renderWithStore } from '../test-utils';
import type { Category, Game } from '../types';
import MediaOverlay from './MediaOverlay';

const cats: Category[] = [{ id: 'arcade', label: 'Arcade', gameIds: ['celeste'] }];

const game = (screenshotUrls: string[]): Game => ({
  id: 'celeste',
  title: 'Celeste',
  developer: 'Maddy',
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
      appId: 504230,
    },
  ],
  controllerLayout: {},
  description: ['x'],
});

describe('MediaOverlay', () => {
  it('shows the single screenshot without nav arrows or thumbnails', () => {
    const { container } = renderWithStore(
      () => <MediaOverlay />,
      (a) => a.setData([game(['game-asset://celeste/s1.jpg'])], cats),
    );
    const imgs = container.querySelectorAll('img');
    expect(imgs).toHaveLength(1);
    expect(imgs[0]).toHaveAttribute('src', 'game-asset://celeste/s1.jpg');
    // No thumbnail strip → only the one main image, no SVG chevrons.
    expect(container.querySelectorAll('svg')).toHaveLength(0);
  });

  it('renders nav arrows and a thumbnail per screenshot when there are several', () => {
    const { container } = renderWithStore(
      () => <MediaOverlay />,
      (a) => a.setData([game(['a.jpg', 'b.jpg', 'c.jpg'])], cats),
    );
    // 2 chevron SVGs (left + right).
    expect(container.querySelectorAll('svg')).toHaveLength(2);
    // 1 main image + 3 thumbnails.
    expect(container.querySelectorAll('img')).toHaveLength(4);
  });

  it('tracks selectedScreenshotIndex for the main image', () => {
    const { container, actions } = renderWithStore(
      () => <MediaOverlay />,
      (a) => a.setData([game(['a.jpg', 'b.jpg', 'c.jpg'])], cats),
    );
    const mainImage = () => container.querySelector('img');
    expect(mainImage()).toHaveAttribute('src', 'a.jpg');

    actions.navigateScreenshot('down');
    expect(mainImage()).toHaveAttribute('src', 'b.jpg');
  });

  it('renders an empty viewer when the game has no screenshots', () => {
    const { container } = renderWithStore(
      () => <MediaOverlay />,
      (a) => a.setData([game([])], cats),
    );
    expect(container.querySelectorAll('img')).toHaveLength(0);
  });
});
