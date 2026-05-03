// SPDX-License-Identifier: GPL-3.0-or-later
/// <reference types="vite/client" />

declare module '*.svg' {
  import type { Component, SVGAttributes } from 'solid-js';

  const SVGComponent: Component<SVGAttributes<SVGSVGElement>>;
  export default SVGComponent;
}
