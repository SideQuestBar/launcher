// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-25 - BottomBar. Renders four gamepad slots (lit up to the connected
// controller count), a context-sensitive set of control hints keyed off the
// current view, and an optional clock.

import { afterEach, describe, expect, it, vi } from 'vitest';
import { t } from '../i18n';
import { launchOption, makeGame, renderWithStore } from '../test-utils';
import { DEFAULT_UI_CONFIG } from '../types';
import BottomBar from './BottomBar';

afterEach(() => vi.useRealTimers());

const gamepadAlt = (n: number) => t('gamepad.alt', { n: String(n) });

describe('BottomBar', () => {
  it('renders four gamepad slots, lit up to the controller count', () => {
    const { getByAltText } = renderWithStore(
      () => <BottomBar />,
      (actions) => {
        actions.setView('main');
        actions.setControllerCount(2);
      },
    );
    const pads = [1, 2, 3, 4].map((n) => getByAltText(gamepadAlt(n)));
    expect(pads).toHaveLength(4);
    const lit = pads.filter((p) => /gamepadActive/.test(p.className));
    expect(lit).toHaveLength(2);
  });

  it('shows the carousel hints (launch/help) on the main view', () => {
    const { getByText, queryByText } = renderWithStore(
      () => <BottomBar />,
      (actions) => actions.setView('main'),
    );
    expect(getByText(t('hints.launch'))).toBeInTheDocument();
    expect(getByText(t('hints.help'))).toBeInTheDocument();
    // Easter-egg-only hints stay hidden.
    expect(queryByText(t('hints.spin'))).toBeNull();
  });

  it('swaps to the spin/tilt hints on the easter-egg view', () => {
    const { getByText, queryByText } = renderWithStore(
      () => <BottomBar />,
      (actions) => actions.setView('easter-egg'),
    );
    expect(getByText(t('hints.spin'))).toBeInTheDocument();
    expect(getByText(t('hints.tilt'))).toBeInTheDocument();
    expect(queryByText(t('hints.launch'))).toBeNull();
  });

  it('hides the category hint when locked to a single game', () => {
    const { queryByText } = renderWithStore(
      () => <BottomBar />,
      (actions) => {
        actions.setView('main');
        actions.setOnlyGameId('celeste');
      },
    );
    expect(queryByText(t('hints.category'))).toBeNull();
  });

  it('renders the clock only when showClock is enabled', () => {
    const { queryByText, getAllByText } = renderWithStore(
      () => <BottomBar />,
      (actions) => {
        actions.setView('main');
        actions.setUiConfig({ ...DEFAULT_UI_CONFIG, showClock: true });
      },
    );
    // A HH:MM clock string contains a colon between digits.
    expect(getAllByText(/\d{1,2}:\d{2}/).length).toBeGreaterThan(0);
    expect(queryByText(t('hints.launch'))).toBeInTheDocument();
  });

  it('labels A as "launch options" for a game with several', () => {
    const multi = makeGame({ id: 'm', launchOptions: [launchOption(), launchOption()] });
    const { getByText, queryByText } = renderWithStore(
      () => <BottomBar />,
      (actions) => {
        actions.setData([multi], [{ id: 'c', label: 'C', gameIds: ['m'] }]);
        actions.setView('main');
      },
    );
    expect(getByText(t('hints.launchOptions'))).toBeInTheDocument();
    expect(queryByText(t('hints.launch'))).toBeNull();
  });

  it('shows only launch/navigate/back while the launch picker is open', () => {
    const multi = makeGame({ id: 'm', launchOptions: [launchOption(), launchOption()] });
    const { getByText, queryByText } = renderWithStore(
      () => <BottomBar />,
      (actions) => {
        actions.setData([multi], [{ id: 'c', label: 'C', gameIds: ['m'] }]);
        actions.setView('main');
        actions.openLaunchPicker();
      },
    );
    expect(getByText(t('hints.launch'))).toBeInTheDocument();
    expect(getByText(t('hints.back'))).toBeInTheDocument();
    expect(queryByText(t('hints.help'))).toBeNull();
    expect(queryByText(t('hints.category'))).toBeNull();
  });
});
