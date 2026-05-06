// SPDX-License-Identifier: GPL-3.0-or-later
/// <reference types="vite/client" />

declare module '*.svg' {
  import type { Component, SVGAttributes } from 'solid-js';

  const SVGComponent: Component<SVGAttributes<SVGSVGElement>>;
  export default SVGComponent;
}

// `@videojs/html` exposes its components as custom elements. SolidJS needs
// IntrinsicElements augmentation so JSX recognises the tag names without
// falling back to `any`.
declare module 'solid-js' {
  namespace JSX {
    interface IntrinsicElements {
      'background-video-player': JSX.HTMLAttributes<HTMLElement>;
      'background-video-skin': JSX.HTMLAttributes<HTMLElement>;
      'background-video': JSX.MediaHTMLAttributes<HTMLVideoElement> & {
        playsinline?: boolean;
        // The v10 background media element accepts `type` as an attribute
        // alongside `src` (the standard `<video>` element only accepts it on
        // `<source>` children, hence the augmentation).
        type?: string;
      };
    }
  }
}

export {};
