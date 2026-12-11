// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-31 - Background. Two cross-fading background layers + a scrim overlay.
// The first layer seeds from the initial url; the CSS url() helper escapes
// quotes/backslashes and falls back to `none` for empty input.

import { render } from '@solidjs/testing-library';
import { createSignal } from 'solid-js';
import { afterEach, describe, expect, it, vi } from 'vitest';
import Background, { SETTLE_MS } from './Background';

afterEach(() => vi.useRealTimers());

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

  const layers = (container: HTMLElement) =>
    Array.from(container.firstChild?.childNodes ?? []).slice(0, 2) as HTMLElement[];

  it('cross-fades to a new url on the other layer once the selection rests', async () => {
    vi.useFakeTimers();
    const [url, setUrl] = createSignal('a.jpg');
    const { container } = render(() => <Background url={url()} />);
    const [a, b] = layers(container);
    setUrl('b.jpg');
    await vi.advanceTimersByTimeAsync(SETTLE_MS - 1);
    expect(b.style.backgroundImage).toBe('none');
    await vi.advanceTimersByTimeAsync(50);
    expect(b.style.backgroundImage).toBe('url("b.jpg")');
    expect(a.style.backgroundImage).toBe('url("a.jpg")');
    expect(b.style.opacity).toBe('1');
    expect(a.style.opacity).toBe('0');
  });

  it('loads only the picture the selection ends on while scrolling', async () => {
    vi.useFakeTimers();
    const [url, setUrl] = createSignal('a.jpg');
    const { container } = render(() => <Background url={url()} />);
    const [a, b] = layers(container);
    for (const next of ['b.jpg', 'c.jpg', 'd.jpg']) {
      setUrl(next);
      await vi.advanceTimersByTimeAsync(SETTLE_MS / 2);
    }
    expect(b.style.backgroundImage).toBe('none');
    await vi.advanceTimersByTimeAsync(SETTLE_MS + 50);
    expect(b.style.backgroundImage).toBe('url("d.jpg")');
    expect(a.style.backgroundImage).toBe('url("a.jpg")');
    expect(b.style.opacity).toBe('1');
  });
});
