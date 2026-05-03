// SPDX-License-Identifier: GPL-3.0-or-later
//
// Smoke spec - exercises the boot → carousel nav → Y-opens-help → exit path.
// One full happy-path session as required by §19 of the test plan.

import allure from '@wdio/allure-reporter';
import { expect } from 'expect-webdriverio';
import { pad } from '../support/pad.js';
import { getFrontendState, getRustState, waitForState } from '../support/state.js';

describe('SideLauncher smoke', () => {
  before(async () => {
    // Give the launcher window time to map and React-ish ready signals to
    // settle. WebKitWebDriver doesn't surface "page idle" the way Chrome
    // does so we lean on an empirical pause.
    await browser.pause(800);
  });

  it('boots into the main view with the carousel populated', async () => {
    const state = await getFrontendState();
    expect(state.view).toBe('main');
    expect(state.games.length).toBeGreaterThan(0);
    expect(state.categories.length).toBeGreaterThan(0);

    allure.addAttachment('boot', await browser.takeScreenshot(), 'image/png');
  });

  it('dpad-right cycles to the next game in the carousel (UI-01)', async () => {
    const before = await getFrontendState();
    const beforeIdx = before.selectedGameIndex;

    await pad().press('dpad_right');
    await pad().wait(150);

    const after = await waitForState((s) => s.selectedGameIndex !== beforeIdx, 2000);
    expect(after.selectedGameIndex).not.toBe(beforeIdx);

    allure.addAttachment('after-dpad-right', await browser.takeScreenshot(), 'image/png');
  });

  it('rb cycles category (UI-02)', async () => {
    const initial = await getFrontendState();
    if (initial.categories.length < 2) {
      // Single-category fixture: skip without failing. UI-03 covers no-op.
      return;
    }
    const before = initial.selectedCategoryId;

    await pad().press('rb');
    await pad().wait(150);

    const after = await waitForState((s) => s.selectedCategoryId !== before, 2000);
    expect(after.selectedCategoryId).not.toBe(before);
    expect(after.selectedGameIndex).toBe(0);
  });

  it('Y from main view opens the help subview (SETT-07)', async () => {
    // Bring carousel back home before pressing Y.
    while ((await getFrontendState()).view !== 'main') {
      await pad().press('b');
      await pad().wait(100);
    }

    await pad().press('y');
    await pad().wait(200);

    const state = await waitForState((s) => s.view === 'settings', 2000);
    expect(state.view).toBe('settings');

    allure.addAttachment('y-opens-help', await browser.takeScreenshot(), 'image/png');
  });

  it('B from help returns to main (SETT-08)', async () => {
    await pad().press('b');
    await pad().wait(150);
    const state = await waitForState((s) => s.view === 'main', 2000);
    expect(state.view).toBe('main');
  });

  it('Rust state mirrors the frontend state', async () => {
    const fe = await getFrontendState();
    const rust = await getRustState();
    // launcherStatus is `menu` when a game is selected and we're idle on
    // the carousel - see `commands::notify_selected_game`.
    expect(['idle', 'menu']).toContain(rust.launcherStatus);
    expect(rust.gameRunning).toBe(false);
    // controllerCount comes from the gilrs thread; our virtual pad
    // counts as 1 (the only connected pad in the test session).
    expect(rust.controllerCount).toBeGreaterThanOrEqual(1);
    expect(fe.gameRunning).toBe(false);
  });
});
