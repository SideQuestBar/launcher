// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-19 - playingViewEvents shim. `dispatchPlayingSubViewInput` must fire
// on the `playing_subview_input` channel so the in-game Help / About-game
// scroll container (which subscribes via the eventBus) receives the action.

import { afterEach, describe, expect, it, vi } from 'vitest';
import { subscribe } from './lib/eventBus';
import { dispatchPlayingSubViewInput } from './playingViewEvents';

const offRefs: Array<() => void> = [];
afterEach(() => {
  while (offRefs.length) offRefs.pop()?.();
});

describe('playingViewEvents', () => {
  it('routes the action onto the playing_subview_input channel', () => {
    const handler = vi.fn();
    offRefs.push(subscribe('playing_subview_input', handler));

    dispatchPlayingSubViewInput('scroll_up');

    expect(handler).toHaveBeenCalledTimes(1);
    expect(handler).toHaveBeenCalledWith('scroll_up');
  });

  it('does not leak onto the panel_input channel', () => {
    const other = vi.fn();
    offRefs.push(subscribe('panel_input', other));

    dispatchPlayingSubViewInput('scroll_down');

    expect(other).not.toHaveBeenCalled();
  });
});
