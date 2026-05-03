// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-23 - TopNotch conditional content. Renders an optional image and/or
// text label; each half is independently gated by a truthy prop.

import { render } from '@solidjs/testing-library';
import { describe, expect, it } from 'vitest';
import TopNotch from './TopNotch';

describe('TopNotch', () => {
  it('renders the image when an image url is provided', () => {
    const { container } = render(() => <TopNotch image="app-asset://notch.png" />);
    const img = container.querySelector('img');
    expect(img).not.toBeNull();
    expect(img).toHaveAttribute('src', 'app-asset://notch.png');
    expect(img).toHaveAttribute('aria-hidden', 'true');
  });

  it('renders the text label when text is provided', () => {
    const { getByText } = render(() => <TopNotch text="Player One" />);
    expect(getByText('Player One')).toBeInTheDocument();
  });

  it('renders both an image and text together', () => {
    const { container, getByText } = render(() => <TopNotch image="app-asset://n.png" text="Hi" />);
    expect(container.querySelector('img')).not.toBeNull();
    expect(getByText('Hi')).toBeInTheDocument();
  });

  it('renders neither when both props are absent', () => {
    const { container } = render(() => <TopNotch />);
    expect(container.querySelector('img')).toBeNull();
    expect(container.querySelector('span')).toBeNull();
  });
});
