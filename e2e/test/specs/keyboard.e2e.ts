// SPDX-License-Identifier: GPL-3.0-or-later
//
// Keyboard input routing around the settings menu. Pins the fixed
// double-dispatch regression where App.tsx's global keydown handler and
// SettingsMenu's own handler both consumed the same Escape press: from the
// help subview one Escape used to close the whole menu instead of stepping
// back to the menu root. Escape maps to the 'y' action (App.tsx KEY_MAP),
// which opens the settings menu at the help subview.

import { expect } from 'expect-webdriverio';
import { getFrontendState, waitForState } from '../support/state.js';

describe('Keyboard routing - settings menu', () => {
  before(async () => {
    await browser.pause(800);
    // Normalise to the main view in case an earlier spec left another
    // view open (Backspace maps to 'b').
    while ((await getFrontendState()).view !== 'main') {
      await browser.keys(['Backspace']);
      await browser.pause(100);
    }
  });

  it('Escape from main opens the settings menu (help subview)', async () => {
    await browser.keys(['Escape']);
    await browser.pause(150);

    const state = await waitForState((s) => s.view === 'settings', 2000);
    expect(state.view).toBe('settings');
  });

  it('Escape from the help subview steps back to the menu root, not out', async () => {
    await browser.keys(['Escape']);
    await browser.pause(150);

    // Before the fix the global handler dispatched alongside SettingsMenu's
    // handler and the whole menu closed here.
    const state = await getFrontendState();
    expect(state.view).toBe('settings');
  });

  it('Escape from the menu root closes the menu back to main', async () => {
    await browser.keys(['Escape']);
    await browser.pause(150);

    const state = await waitForState((s) => s.view === 'main', 2000);
    expect(state.view).toBe('main');
  });
});
