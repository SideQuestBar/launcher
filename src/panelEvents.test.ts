// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-18 - panelEvents shim. `dispatchPanelInput` must fire on the
// `panel_input` channel so the carousel info panel (which subscribes via the
// eventBus) receives the scroll action.

import { afterEach, describe, expect, it, vi } from 'vitest';
import { subscribe } from './lib/eventBus';
import { dispatchPanelInput } from './panelEvents';

const offRefs: Array<() => void> = [];
afterEach(() => {
  while (offRefs.length) offRefs.pop()?.();
});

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
});
