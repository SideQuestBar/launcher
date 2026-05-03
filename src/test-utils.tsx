// SPDX-License-Identifier: GPL-3.0-or-later
// Shared harness for component tests: render a component inside a live
// `LauncherStoreProvider` and hand the test the store actions/state so it can
// seed scenarios (set the view, controller count, games, …) and assert on the
// reactively-updated DOM. Excluded from coverage in vitest.config.ts.

import { render } from '@solidjs/testing-library';
import type { JSX } from 'solid-js';
import {
  type LauncherActions,
  type LauncherState,
  LauncherStoreProvider,
  useLauncherStore,
} from './store';
import type { Game, LaunchOption } from './types';

export interface StoreRenderResult extends ReturnType<typeof render> {
  state: LauncherState;
  actions: LauncherActions;
}

/**
 * Render `ui` under the launcher store. `seed` runs after the initial render
 * with the live store handle; mutations made there flow back into the DOM via
 * SolidJS reactivity before the test makes its assertions.
 */
export function renderWithStore(
  ui: () => JSX.Element,
  seed?: (actions: LauncherActions, state: LauncherState) => void,
): StoreRenderResult {
  let store: [LauncherState, LauncherActions] | undefined;
  function Probe() {
    store = useLauncherStore();
    return null;
  }
  const result = render(() => (
    <LauncherStoreProvider>
      <Probe />
      {ui()}
    </LauncherStoreProvider>
  ));
  if (!store) throw new Error('store probe failed to capture the store');
  if (seed) seed(store[1], store[0]);
  return Object.assign(result, { state: store[0], actions: store[1] });
}

/** A launch option with no label/description/image - override what matters. */
export function launchOption(overrides: Partial<LaunchOption> = {}): LaunchOption {
  return {
    label: null,
    description: null,
    imageUrl: null,
    personalSave: false,
    type: 'executable',
    path: '/bin/true',
    args: [],
    ...overrides,
  } as LaunchOption;
}

/** Minimal valid `Game` with a single launch option. */
export function makeGame(overrides: Partial<Game> = {}): Game {
  const id = overrides.id ?? 'celeste';
  return {
    id,
    title: id,
    developer: 'Test',
    players: '1',
    country: ['US'],
    releaseDate: '2024',
    screenshotUrls: [],
    description: ['a'],
    launchOptions: [launchOption()],
    controllerLayout: {},
    ...overrides,
  };
}
