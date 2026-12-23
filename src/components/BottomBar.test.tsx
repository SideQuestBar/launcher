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

  it('drops the navigate hint when locked to a single game', () => {
    const { queryByText } = renderWithStore(
      () => <BottomBar />,
      (actions) => {
        actions.setData([makeGame({ id: 'celeste' })], []);
        actions.setView('main');
        actions.setOnlyGameId('celeste');
      },
    );
    expect(queryByText(t('hints.navigate'))).toBeNull();
    expect(queryByText(t('hints.launch'))).toBeInTheDocument();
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
  });

  it('offers sign-in only when player sign-in is enabled', () => {
    const off = renderWithStore(
      () => <BottomBar />,
      (actions) => actions.setView('main'),
    );
    expect(off.queryByText(t('hints.signIn'))).toBeNull();
    off.unmount();

    const on = renderWithStore(
      () => <BottomBar />,
      (actions) => {
        actions.setView('main');
        actions.setPlayer({ enabled: true });
      },
    );
    expect(on.getByText(t('hints.signIn'))).toBeInTheDocument();
    expect(on.queryByText(t('hints.favorite'))).toBeNull();
  });

  it('shows the favourite hint for a signed-in player, matching the game', () => {
    const { getByText, queryByText, actions } = renderWithStore(
      () => <BottomBar />,
      (actions) => {
        actions.setData([makeGame({ id: 'hk' })], [{ id: 'all', label: 'All', gameIds: ['hk'] }]);
        actions.setView('main');
        actions.setPlayer({ enabled: true, info: { id: 'u1', name: 'Ada', image: null } });
      },
    );
    expect(getByText(t('hints.account'))).toBeInTheDocument();
    expect(getByText(t('hints.favorite'))).toBeInTheDocument();
    actions.setPlayer({ favorites: ['hk'] });
    expect(getByText(t('hints.unfavorite'))).toBeInTheDocument();
    expect(queryByText(t('hints.favorite'))).toBeNull();
  });
});
