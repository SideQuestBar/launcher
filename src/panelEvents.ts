// SPDX-License-Identifier: GPL-3.0-or-later
// Thin compatibility shim - see `src/lib/eventBus.ts` for the actual impl.
import { dispatch, type PanelAction } from './lib/eventBus';

export type { PanelAction };

export function dispatchPanelInput(action: PanelAction): void {
  dispatch('panel_input', action);
}

let panelScroller: HTMLElement | null = null;

/** CenterPanel registers its description scroller here (null on unmount). */
export function registerPanelScroller(el: HTMLElement | null): void {
  panelScroller = el;
}

/**
 * Whether "down" has nothing left to scroll in the info panel - true when
 * there is no scroller, it fits, or it is scrolled to the end. Down then
 * moves on to the launch-options picker instead of scrolling.
 */
export function isPanelScrolledToBottom(): boolean {
  if (!panelScroller) return true;
  const { scrollTop, clientHeight, scrollHeight } = panelScroller;
  // A pixel of slack: fractional scroll positions under UI scaling never
  // quite reach scrollHeight.
  return scrollTop + clientHeight >= scrollHeight - 1;
}
