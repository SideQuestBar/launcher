// SPDX-License-Identifier: GPL-3.0-or-later
// InGameMenu - what is being played, the entries and who is playing on the
// left, tabs on the right. Input is routed by dispatchAction; tabs, scrolling
// and the leaderboard's period arrive over the event bus.

import { fireEvent, render, waitFor } from '@solidjs/testing-library';
import { invoke } from '@tauri-apps/api/core';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { clearLeaderboardCache } from '../hooks/useLeaderboardPage';
import { t } from '../i18n';
import { dispatch } from '../lib/eventBus';
import type { LeaderboardPage } from '../lib/leaderboard';
import { configureUsage, flushUsage } from '../lib/usage';
import { launchOption, makeGame } from '../test-utils';
import {
  DEFAULT_PLAYER_STATE,
  DEFAULT_UI_CONFIG,
  type Game,
  type InGameMenuConfig,
  type LaunchOption,
  type PlayerUiState,
} from '../types';
import InGameMenu, { buildMenuItems, type PlayingMenuItem, SCROLL_STEP_PX } from './InGameMenu';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));

const ps2 = (over: Partial<LaunchOption> = {}) =>
  launchOption({ type: 'pcsx2', isoPath: '/g/t.iso', ...over } as Partial<LaunchOption>);

const guest: PlayerUiState = { ...DEFAULT_PLAYER_STATE, enabled: true, personalSaves: true };
const ada: PlayerUiState = { ...guest, info: { id: 'u1', name: 'Ada', image: null } };

interface Setup {
  game?: Partial<Game>;
  /** The option it was started with; null when the backend didn't say. */
  option?: number | null;
  player?: PlayerUiState;
  config?: Partial<InGameMenuConfig>;
  helpHtml?: string;
  selectedIndex?: number;
  restart?: boolean;
  onItem?: (id: PlayingMenuItem['id']) => void;
}

function open(setup: Setup = {}) {
  const game = makeGame({ id: 'thps4', title: 'THPS4', ...setup.game });
  const index = setup.option === undefined ? 0 : setup.option;
  return render(() => (
    <InGameMenu
      game={game}
      started={index === null ? null : { index, option: game.launchOptions[index] }}
      player={setup.player ?? guest}
      sessionSecs={26 * 60}
      stationSecs={25 * 3600}
      items={buildMenuItems({ showRestart: setup.restart ?? false, showSettings: true })}
      selectedIndex={setup.selectedIndex ?? 0}
      config={{ ...DEFAULT_UI_CONFIG.inGameMenu, ...setup.config }}
      helpHtml={setup.helpHtml ?? ''}
      generalHelpHtml="<p>General help</p>"
      onItem={setup.onItem ?? (() => {})}
    />
  ));
}

const board: LeaderboardPage = {
  leaderboard: {
    id: 'lb1',
    name: 'Alcatraz Highscore',
    description: null,
    unit: 'points',
    order: 'desc',
    format: 'number',
    periods: ['day', 'all'],
  },
  period: 'day',
  entries: [{ rank: 1, name: 'Grace', score: 900, detail: null, me: false }],
  me: null,
} as unknown as LeaderboardPage;

const TABS = [
  () => t('playing.controlsTab'),
  () => t('leaderboard.title'),
  () => t('playing.aboutGame'),
];
const activeTab = (r: ReturnType<typeof open>) =>
  TABS.map((name) => r.queryByRole('button', { name: name() })).find(
    (tab) => tab?.getAttribute('aria-current') === 'true',
  )?.textContent;

beforeEach(() => {
  clearLeaderboardCache();
  vi.mocked(invoke).mockResolvedValue(board);
});
afterEach(() => vi.clearAllMocks());

describe('buildMenuItems', () => {
  it('starts with Resume and ends with a danger Exit, with the rest as allowed', () => {
    const ids = (showRestart: boolean, showSettings: boolean) =>
      buildMenuItems({ showRestart, showSettings }).map((i) => i.id);
    expect(ids(true, true)).toEqual(['resume', 'restart', 'settings', 'exit']);
    expect(ids(false, false)).toEqual(['resume', 'exit']);
    const [, , , exit] = buildMenuItems({ showRestart: true, showSettings: true });
    expect(exit.danger).toBe(true);
  });
});

describe('InGameMenu entries', () => {
  it('marks the selected entry and hands a click on', () => {
    const onItem = vi.fn();
    const { getByRole } = open({ selectedIndex: 1, restart: true, onItem });
    const restart = getByRole('button', { name: t('playing.restartGame') });
    expect(restart).toHaveAttribute('aria-current', 'true');
    fireEvent.click(restart);
    expect(onItem).toHaveBeenCalledWith('restart');
  });
});

describe('what was started', () => {
  const options = [
    ps2({ label: 'Shared save', description: 'Carry on.' }),
    ps2({ label: 'Personal save', description: 'three save slots', personalSave: true }),
    launchOption({ label: 'Alcatraz', description: 'Highest score wins.' }),
  ];

  it('names the launch option with its description', () => {
    const { getByTestId } = open({ game: { launchOptions: options }, option: 2 });
    expect(getByTestId('started-with').textContent).toBe(
      `${t('playing.startedWith')}AlcatrazHighest score wins.`,
    );
  });

  it('says what becomes of the progress, a personal save in its own words', () => {
    const shared = open({ game: { launchOptions: options } });
    expect(shared.getByTestId('started-with')).toHaveTextContent(t('playing.progressShared'));
    shared.unmount();
    const own = open({ game: { launchOptions: options }, option: 1, player: ada });
    expect(own.getByTestId('started-with')).toHaveTextContent(t('playing.progressCard'));
    expect(own.queryByText('three save slots')).toBeNull();
  });

  it('is left out where there is nothing to say', () => {
    expect(open().queryByTestId('started-with')).toBeNull();
    expect(open({ option: null }).queryByTestId('started-with')).toBeNull();
  });
});

describe('who is playing', () => {
  const times = (el: HTMLElement) =>
    [...el.querySelectorAll('dl > div')].map((each) => each.textContent);

  it("adds the session to the player's own time on the game", () => {
    const stats = { playtimeSecs: 1, sessions: 1, games: 1, lastPlayed: null, mostPlayed: null };
    const player = (playtimeByGame: Record<string, number> | null): PlayerUiState => ({
      ...ada,
      stats: { ...stats, playtimeByGame },
    });
    const known = open({ player: player({ thps4: 3600 }) });
    expect(known.getByText('Ada')).toBeInTheDocument();
    expect(times(known.getByTestId('ingame-player'))).toEqual([
      `${t('playing.session')}26m`,
      `${t('playing.overall')}1h 26m`,
    ]);
    known.unmount();
    const first = open({ player: player({}) });
    expect(times(first.getByTestId('ingame-player'))[1]).toBe(`${t('playing.overall')}26m`);
    first.unmount();
    // An older platform doesn't say: not the station's time under their name.
    const older = open({ player: player(null) });
    expect(times(older.getByTestId('ingame-player'))[1]).toBe(`${t('playing.onStation')}25h`);
  });

  it('is a guest where players can sign in, and nobody where they cannot', () => {
    const { getByText, getByTestId, unmount } = open();
    expect(getByText(t('playing.guest'))).toBeInTheDocument();
    expect(times(getByTestId('ingame-player'))[1]).toBe(`${t('playing.onStation')}25h`);
    unmount();
    expect(open({ player: DEFAULT_PLAYER_STATE }).queryByText(t('playing.guest'))).toBeNull();
  });
});

describe('controls and help', () => {
  it('comes first, with the controller layout above the help', () => {
    const r = open({
      game: { controllerLayout: { a: 'Jump' } },
      helpHtml: '<p>Per-game help</p>',
    });
    expect(activeTab(r)).toBe(t('playing.controlsTab'));
    expect(r.getByRole('heading', { name: t('help.controls') })).toBeInTheDocument();
    const text = r.getByTestId('ingame-content').textContent ?? '';
    expect(text.indexOf('Jump')).toBeLessThan(text.indexOf('Per-game help'));
    expect(r.queryByText('General help')).toBeNull();
  });

  it('shows where the PlayStation buttons are for an emulated game', () => {
    const r = open({ game: { launchOptions: [ps2()] } });
    expect(
      r.getByRole('heading', { name: t('playing.consoleTitle', { console: 'PlayStation 2' }) }),
    ).toBeInTheDocument();
    expect(r.getByRole('img', { name: t('playing.cross') })).toBeInTheDocument();
    expect(r.queryByText('General help')).toBeNull();
  });

  it("falls back to the launcher's help for a game that says nothing", () => {
    expect(open().getByText('General help')).toBeInTheDocument();
  });
});

describe('tabs', () => {
  const challenge = {
    launchOptions: [ps2({ label: 'Play' }), launchOption({ leaderboard: 'lb1' })],
  };

  it('switch in a circle, and are counted', () => {
    const counted: string[] = [];
    configureUsage((counts) => {
      for (const c of counts) counted.push(`${c.kind}:${c.dim}`);
    });
    const r = open({ game: challenge, option: 1 });
    const seen = [activeTab(r)];
    for (const dir of ['next', 'next', 'next', 'prev'] as const) {
      dispatch('playing_tab', dir);
      seen.push(activeTab(r));
    }
    flushUsage();
    configureUsage(null);
    expect(seen).toEqual([TABS[0](), TABS[1](), TABS[2](), TABS[0](), TABS[2]()]);
    expect(counted.sort()).toEqual([
      'game_help:thps4',
      'ingame_menu:about',
      'ingame_menu:help',
      'ingame_menu:leaderboard',
    ]);
  });

  it('only has a leaderboard for an option with one, where there is a platform', () => {
    const name = { name: t('leaderboard.title') };
    const other = open({ game: challenge, option: 0 });
    expect(other.queryByRole('button', name)).toBeNull();
    other.unmount();
    const offline = open({ game: challenge, option: 1, player: DEFAULT_PLAYER_STATE });
    expect(offline.queryByRole('button', name)).toBeNull();
  });

  it('follow the config, down to none', () => {
    const none = open({ config: { showHelp: false, showAboutGame: false } });
    expect(none.queryByTestId('ingame-content')).toBeNull();
    expect(none.getByRole('button', { name: t('playing.resumeGame') })).toBeInTheDocument();
    dispatch('playing_tab', 'next');
    expect(none.queryByTestId('ingame-content')).toBeNull();
  });

  it('scroll with the right stick', () => {
    const scrollBy = vi
      .spyOn(HTMLElement.prototype, 'scrollBy')
      .mockImplementation(() => undefined);
    open();
    dispatch('playing_scroll', 'down');
    expect(scrollBy).toHaveBeenLastCalledWith({ top: SCROLL_STEP_PX, behavior: 'smooth' });
    dispatch('playing_scroll', 'up');
    expect(scrollBy).toHaveBeenLastCalledWith({ top: -SCROLL_STEP_PX, behavior: 'smooth' });
    scrollBy.mockRestore();
  });
});

describe('leaderboard', () => {
  const game = { launchOptions: [ps2({ leaderboard: 'lb1' })] };

  it("shows the running option's, and another period on request", async () => {
    const r = open({ game });
    expect(invoke).not.toHaveBeenCalled();
    dispatch('playing_tab', 'next');
    await waitFor(() => expect(r.getByText('Grace')).toBeInTheDocument());
    expect(r.getByRole('heading', { name: 'Alcatraz Highscore' })).toBeInTheDocument();
    dispatch('leaderboard_input', 'next');
    await waitFor(() =>
      expect(invoke).toHaveBeenLastCalledWith('get_leaderboard', { id: 'lb1', period: 'all' }),
    );
  });

  it("says when it can't be reached", async () => {
    vi.mocked(invoke).mockRejectedValue({ kind: 'remote' });
    const r = open({ game });
    dispatch('playing_tab', 'next');
    await waitFor(() => expect(r.getByText(t('leaderboard.unavailable'))).toBeInTheDocument());
  });
});

describe('about the game', () => {
  it('shows the description as the plain text it is', () => {
    const description = [
      'One ![x](https://tracker.invalid/a.png) <video src="https://tracker.invalid/v" autoplay>',
      'Two *stars* & 1 < 2.',
    ];
    const r = open({ game: { description, developer: 'Neversoft', publisher: 'Activision' } });
    dispatch('playing_tab', 'next');
    for (const text of description) expect(r.getByText(text).tagName).toBe('P');
    expect(r.container.querySelector('[src*="tracker"]')).toBeNull();
    expect(
      r.getByText(
        t('game.developedByPublished', { developer: 'Neversoft', publisher: 'Activision' }),
      ),
    ).toBeInTheDocument();
  });
});
