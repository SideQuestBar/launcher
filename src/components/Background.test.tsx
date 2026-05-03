// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-31 - Background. Two cross-fading background layers + a scrim overlay.
// The first layer seeds from the initial url; the CSS url() helper escapes
// quotes/backslashes and falls back to `none` for empty input.

import { render } from '@solidjs/testing-library';
import { describe, expect, it } from 'vitest';
import Background from './Background';

describe('Background', () => {
  it('renders two background layers plus an overlay', () => {
    const { container } = render(() => <Background url="game-asset://celeste/bg.jpg" />);
    const root = container.firstChild as HTMLElement;
    expect(root.childNodes).toHaveLength(3);
  });

  it('seeds the first layer with the provided url, wrapped in url("...")', () => {
    const { container } = render(() => <Background url="game-asset://celeste/bg.jpg" />);
    const layerA = container.firstChild?.firstChild as HTMLElement;
    expect(layerA.style.backgroundImage).toBe('url("game-asset://celeste/bg.jpg")');
  });

  it('renders a valid layer even with an empty url', () => {
    const { container } = render(() => <Background url="" />);
    const layerA = container.firstChild?.firstChild as HTMLElement;
    // cssUrl('') → 'none' keeps the CSS property valid.
    expect(layerA.style.backgroundImage).toBe('none');
  });
});
