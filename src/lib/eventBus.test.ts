// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-11 - eventBus. Type-safe dispatch / subscribe across panel_input
// and playing_subview_input channels.

import { afterEach, describe, expect, it, vi } from 'vitest';
import { dispatch, subscribe } from './eventBus';

const offRefs: Array<() => void> = [];
afterEach(() => {
  while (offRefs.length) offRefs.pop()?.();
});

describe('eventBus', () => {
  it('subscribers receive matching events with detail.action unwrapped', () => {
    const handler = vi.fn();
    offRefs.push(subscribe('panel_input', handler));
    dispatch('panel_input', 'scroll_up');
    expect(handler).toHaveBeenCalledTimes(1);
    expect(handler).toHaveBeenCalledWith('scroll_up');
  });

  it('multiple subscribers all receive each event', () => {
    const a = vi.fn();
    const b = vi.fn();
    offRefs.push(subscribe('panel_input', a));
    offRefs.push(subscribe('panel_input', b));
    dispatch('panel_input', 'scroll_down');
    expect(a).toHaveBeenCalledTimes(1);
    expect(a).toHaveBeenCalledWith('scroll_down');
    expect(b).toHaveBeenCalledTimes(1);
    expect(b).toHaveBeenCalledWith('scroll_down');
  });

  it('different channels are isolated', () => {
    const panel = vi.fn();
    const playing = vi.fn();
    offRefs.push(subscribe('panel_input', panel));
    offRefs.push(subscribe('playing_subview_input', playing));
    dispatch('panel_input', 'scroll_up');
    expect(panel).toHaveBeenCalledTimes(1);
    expect(playing).not.toHaveBeenCalled();
  });

  it('the unsubscribe function detaches the handler', () => {
    const handler = vi.fn();
    const off = subscribe('panel_input', handler);
    off();
    dispatch('panel_input', 'scroll_up');
    expect(handler).not.toHaveBeenCalled();
  });

  it('dispatch without subscribers is a no-op', () => {
    expect(() => dispatch('panel_input', 'scroll_up')).not.toThrow();
  });
});
