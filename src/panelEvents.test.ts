// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-18 - panelEvents shim. `dispatchPanelInput` must fire on the
// `panel_input` channel so the carousel info panel (which subscribes via the
// eventBus) receives the scroll action.

import { afterEach, describe, expect, it, vi } from 'vitest';
import { subscribe } from './lib/eventBus';
import { dispatchPanelInput, isPanelScrolledToBottom, registerPanelScroller } from './panelEvents';

const offRefs: Array<() => void> = [];
afterEach(() => {
  while (offRefs.length) offRefs.pop()?.();
  registerPanelScroller(null);
});

function fakeScroller(scrollTop: number, clientHeight: number, scrollHeight: number): HTMLElement {
  const el = document.createElement('div');
  Object.defineProperty(el, 'scrollTop', { value: scrollTop });
  Object.defineProperty(el, 'clientHeight', { value: clientHeight });
  Object.defineProperty(el, 'scrollHeight', { value: scrollHeight });
  return el;
}

describe('panelEvents', () => {
  it('routes the action onto the panel_input channel', () => {
    const handler = vi.fn();
    offRefs.push(subscribe('panel_input', handler));

    dispatchPanelInput('scroll_down');

    expect(handler).toHaveBeenCalledTimes(1);
    expect(handler).toHaveBeenCalledWith('scroll_down');
  });

  it('does not leak onto the playing_subview_input channel', () => {
    const other = vi.fn();
    offRefs.push(subscribe('playing_subview_input', other));

    dispatchPanelInput('scroll_up');

    expect(other).not.toHaveBeenCalled();
  });

  it('reports the bottom when no scroller is registered', () => {
    expect(isPanelScrolledToBottom()).toBe(true);
  });

  it('reports the bottom only once the description is scrolled to its end', () => {
    registerPanelScroller(fakeScroller(0, 100, 300));
    expect(isPanelScrolledToBottom()).toBe(false);
    registerPanelScroller(fakeScroller(199.5, 100, 300));
    expect(isPanelScrolledToBottom()).toBe(true);
    // Content that fits needs no scrolling at all.
    registerPanelScroller(fakeScroller(0, 100, 100));
    expect(isPanelScrolledToBottom()).toBe(true);
  });
});
