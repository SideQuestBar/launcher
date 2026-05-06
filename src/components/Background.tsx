// SPDX-License-Identifier: GPL-3.0-or-later
import { createEffect, createSignal, untrack } from 'solid-js';
import s from './Background.module.css';

interface Props {
  url: string;
}

export default function Background(props: Props) {
  const [layerA, setLayerA] = createSignal(props.url);
  const [layerB, setLayerB] = createSignal('');
  const [activeLayer, setActiveLayer] = createSignal<'a' | 'b'>('a');

  createEffect(() => {
    const newUrl = props.url;
    if (untrack(activeLayer) === 'a') {
      // A is visible, load into B then swap
      setLayerB(newUrl);
      requestAnimationFrame(() => setActiveLayer('b'));
    } else {
      // B is visible, load into A then swap
      setLayerA(newUrl);
      requestAnimationFrame(() => setActiveLayer('a'));
    }
  });

  return (
    <>
      <div
        class={s.bgLayer}
        style={{
          'background-image': `url(${layerA()})`,
          opacity: activeLayer() === 'a' ? 1 : 0,
        }}
      />
      <div
        class={s.bgLayer}
        style={{
          'background-image': `url(${layerB()})`,
          opacity: activeLayer() === 'b' ? 1 : 0,
        }}
      />
      <div class={s.bgOverlay} />
    </>
  );
}
