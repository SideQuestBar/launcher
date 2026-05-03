// SPDX-License-Identifier: GPL-3.0-or-later
import { createEffect, createSignal, onCleanup, untrack } from 'solid-js';
import s from './Background.module.css';

interface Props {
  url: string;
}

/**
 * Wrap a URL in `url("...")` with backslash-escaped backslashes and quotes.
 * Bare `url(...)` interpolation breaks the CSS parser the moment the path
 * contains whitespace or a `)`; quoting + escaping is the standards-compliant
 * form. Empty input yields the literal `none` to keep the property valid.
 */
function cssUrl(url: string): string {
  if (!url) return 'none';
  const escaped = url.replace(/\\/g, '\\\\').replace(/"/g, '\\"');
  return `url("${escaped}")`;
}

export default function Background(props: Props) {
  const [layerA, setLayerA] = createSignal(props.url);
  const [layerB, setLayerB] = createSignal('');
  const [activeLayer, setActiveLayer] = createSignal<'a' | 'b'>('a');

  let pendingRaf: number | null = null;
  createEffect(() => {
    const newUrl = props.url;
    if (pendingRaf !== null) cancelAnimationFrame(pendingRaf);
    if (untrack(activeLayer) === 'a') {
      setLayerB(newUrl);
      pendingRaf = requestAnimationFrame(() => {
        pendingRaf = null;
        setActiveLayer('b');
      });
    } else {
      setLayerA(newUrl);
      pendingRaf = requestAnimationFrame(() => {
        pendingRaf = null;
        setActiveLayer('a');
      });
    }
  });

  onCleanup(() => {
    if (pendingRaf !== null) cancelAnimationFrame(pendingRaf);
  });

  return (
    <div class={s.root}>
      <div
        class={s.bgLayer}
        style={{
          'background-image': cssUrl(layerA()),
          opacity: activeLayer() === 'a' ? 1 : 0,
        }}
      />
      <div
        class={s.bgLayer}
        style={{
          'background-image': cssUrl(layerB()),
          opacity: activeLayer() === 'b' ? 1 : 0,
        }}
      />
      <div class={s.bgOverlay} />
    </div>
  );
}
