// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-20 - settingsEvents. The settings menu registers a single exclusive
// input handler (unlike the multi-subscriber eventBus channels) and the
// App.tsx dispatcher routes controller actions through it. A one-shot
// "initial subview" hint lets the Y-button shortcut open the menu straight on
// the help page; consuming it clears it so a later plain open lands on root.

import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  consumeSettingsInitialSubView,
  dispatchSettingsInput,
  registerSettingsInputHandler,
  setSettingsInitialSubView,
} from './settingsEvents';

afterEach(() => {
  // Drain any handler left registered and clear a pending subview so cases
  // stay isolated (module state is a singleton).
  registerSettingsInputHandler(() => {})();
  consumeSettingsInitialSubView();
});

describe('settingsEvents - input handler', () => {
  it('routes dispatched actions to the active handler', () => {
    const handler = vi.fn();
    registerSettingsInputHandler(handler);

    dispatchSettingsInput('a');

    expect(handler).toHaveBeenCalledWith('a');
  });

  it('is a no-op when no handler is registered', () => {
    expect(() => dispatchSettingsInput('b')).not.toThrow();
  });

  it('unregister detaches the handler', () => {
    const handler = vi.fn();
    const off = registerSettingsInputHandler(handler);
    off();

    dispatchSettingsInput('x');

    expect(handler).not.toHaveBeenCalled();
  });

  it('registering a second handler replaces the first (single active consumer)', () => {
    const first = vi.fn();
    const second = vi.fn();
    registerSettingsInputHandler(first);
    registerSettingsInputHandler(second);

    dispatchSettingsInput('y');

    expect(first).not.toHaveBeenCalled();
    expect(second).toHaveBeenCalledWith('y');
  });

  it('a stale unregister does not detach a newer handler', () => {
    // Mount-before-cleanup ordering during a view transition: the outgoing
    // menu's cleanup runs after the incoming one has already registered.
    const first = vi.fn();
    const second = vi.fn();
    const offFirst = registerSettingsInputHandler(first);
    registerSettingsInputHandler(second);
    offFirst();

    dispatchSettingsInput('a');

    expect(first).not.toHaveBeenCalled();
    expect(second).toHaveBeenCalledWith('a');
  });
});

describe('settingsEvents - initial subview one-shot', () => {
  it('returns null when nothing is pending', () => {
    expect(consumeSettingsInitialSubView()).toBeNull();
  });

  it('consume returns the set value exactly once', () => {
    setSettingsInitialSubView('help');

    expect(consumeSettingsInitialSubView()).toBe('help');
    // Second consume sees the cleared value.
    expect(consumeSettingsInitialSubView()).toBeNull();
  });

  it('a later set overrides the previous pending value', () => {
    setSettingsInitialSubView('help');
    setSettingsInitialSubView('preferences');

    expect(consumeSettingsInitialSubView()).toBe('preferences');
  });

  it('setting null clears a pending subview', () => {
    setSettingsInitialSubView('help');
    setSettingsInitialSubView(null);

    expect(consumeSettingsInitialSubView()).toBeNull();
  });
});
