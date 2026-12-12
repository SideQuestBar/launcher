// SPDX-License-Identifier: GPL-3.0-or-later
import { createEffect, createSignal, on, onCleanup, untrack } from 'solid-js';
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

/**
 * How long the selection has to rest before its picture is loaded. Loading
 * and decoding a full-screen image stalls the page for a few frames, which
 * only shows while something moves: so not on every step of a scroll, and
 * not before the carousel's 380 ms selection animation is over.
 */
export const SETTLE_MS = 420;

/** Resolves once `url` is decoded (or failed to), off the main thread where the engine can. */
function decoded(url: string): { image: HTMLImageElement | null; ready: Promise<unknown> } {
  if (!url) return { image: null, ready: Promise.resolve() };
  const image = new Image();
  image.src = url;
  const ready =
    typeof image.decode === 'function' ? image.decode().catch(() => undefined) : Promise.resolve();
  return { image, ready };
}

export default function Background(props: Props) {
  const [layerA, setLayerA] = createSignal(props.url);
  const [layerB, setLayerB] = createSignal('');
  const [activeLayer, setActiveLayer] = createSignal<'a' | 'b'>('a');

  let settleTimer: ReturnType<typeof setTimeout> | undefined;
  let pendingRaf: number | null = null;
  let request = 0;
  // Keeps the shown picture's decoded pixels alive: the fade starts from a
  // bitmap that is ready instead of decoding it on the first painted frame.
  const shown: { image: HTMLImageElement | null } = { image: null };

  const show = (url: string, image: HTMLImageElement | null) => {
    shown.image = image;
    const next = untrack(activeLayer) === 'a' ? 'b' : 'a';
    (next === 'a' ? setLayerA : setLayerB)(url);
    pendingRaf = requestAnimationFrame(() => {
      pendingRaf = null;
      setActiveLayer(next);
    });
  };

  createEffect(
    on(
      () => props.url,
      (url) => {
        const mine = ++request;
        clearTimeout(settleTimer);
        if (pendingRaf !== null) cancelAnimationFrame(pendingRaf);
        pendingRaf = null;
        settleTimer = setTimeout(() => {
          const { image, ready } = decoded(url);
          void ready.then(() => {
            if (mine === request) show(url, image);
          });
        }, SETTLE_MS);
      },
      { defer: true },
    ),
  );

  onCleanup(() => {
    request++;
    clearTimeout(settleTimer);
    if (pendingRaf !== null) cancelAnimationFrame(pendingRaf);
    shown.image = null;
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
