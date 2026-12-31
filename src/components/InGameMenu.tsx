// SPDX-License-Identifier: GPL-3.0-or-later
import {
  Gamepad2,
  Info,
  LogOut,
  Play,
  RotateCcw,
  Save,
  Settings as SettingsIcon,
  Trophy,
  UserRound,
} from 'lucide-solid';
import {
  createEffect,
  createMemo,
  createSignal,
  For,
  type JSX,
  Match,
  on,
  onCleanup,
  onMount,
  Show,
  Switch,
} from 'solid-js';
import { clearLeaderboardCache, useLeaderboardPage } from '../hooks/useLeaderboardPage';
import { t } from '../i18n';
import { formatCountries } from '../lib/country';
import { subscribe } from '../lib/eventBus';
import { formatDuration } from '../lib/formatDuration';
import { playStationConsole } from '../lib/playstation';
import { keepsProgress, progressFate } from '../lib/progress';
import { countGame, countUsage } from '../lib/usage';
import type { Game, InGameMenuConfig, PlayerUiState, PlayingTab, StartedOption } from '../types';
import ControlHint from './ControlHint';
import ControllerLayout, { hasControllerLayout } from './ControllerLayout';
import s from './InGameMenu.module.css';
import { launchOptionLabel } from './LaunchOptionsPicker';
import LeaderboardTable, { LeaderboardPeriods } from './LeaderboardTable';
import PlayerAvatar from './PlayerAvatar';

/** Pixels scrolled per tick of the right stick. */
export const SCROLL_STEP_PX = 96;

export interface PlayingMenuItem {
  id: 'resume' | 'restart' | 'settings' | 'exit';
  label: string;
  icon: () => JSX.Element;
  danger?: boolean;
}

/**
 * The entries of the in-game menu. Resume is always the first, so A dismisses
 * the menu from the default focus. Restart game follows it when the launch
 * option allows it, Settings when the config does (`inGameMenu`). Exit game is
 * always last and always there. Restarting or shutting down the station is
 * intentionally not offered: that lives in the main menu.
 */
export function buildMenuItems(shown: {
  showRestart: boolean;
  showSettings: boolean;
}): PlayingMenuItem[] {
  const items: PlayingMenuItem[] = [
    { id: 'resume', label: t('playing.resumeGame'), icon: () => <Play /> },
  ];
  if (shown.showRestart)
    items.push({ id: 'restart', label: t('playing.restartGame'), icon: () => <RotateCcw /> });
  if (shown.showSettings)
    items.push({ id: 'settings', label: t('menu.settings'), icon: () => <SettingsIcon /> });
  items.push({
    id: 'exit',
    label: t('game.closeGameButton'),
    icon: () => <LogOut />,
    danger: true,
  });
  return items;
}

/** What the running game has to say about playing it. */
export function hasOwnHelp(game: Game | null, started: StartedOption | null): boolean {
  if (!game) return false;
  return (
    !!game.helpMd?.trim() ||
    hasControllerLayout(game) ||
    playStationConsole(game, started?.option ?? null) !== null
  );
}

/**
 * The tabs next to the menu, in order: it opens on the first, how to play.
 * `leaderboard`: the running option has one.
 */
export function buildPlayingTabs(shown: {
  showHelp: boolean;
  leaderboard: boolean;
  showAboutGame: boolean;
}): PlayingTab[] {
  const tabs: PlayingTab[] = [];
  if (shown.showHelp) tabs.push('help');
  if (shown.leaderboard) tabs.push('leaderboard');
  if (shown.showAboutGame) tabs.push('about');
  return tabs;
}

const TABS: Record<PlayingTab, { icon: () => JSX.Element; label: () => string }> = {
  help: { icon: () => <Gamepad2 />, label: () => t('playing.controlsTab') },
  leaderboard: { icon: () => <Trophy />, label: () => t('leaderboard.title') },
  about: { icon: () => <Info />, label: () => t('playing.aboutGame') },
};

interface Props {
  game: Game | null;
  started: StartedOption | null;
  player: PlayerUiState;
  /** Seconds in this session, and on this game on this station so far. */
  sessionSecs: number;
  stationSecs: number;
  items: PlayingMenuItem[];
  selectedIndex: number;
  /** Which tabs and entries the config allows. */
  config: InGameMenuConfig;
  /** The game's `help.md` and the launcher's own help, rendered. */
  helpHtml: string;
  generalHelpHtml: string;
  onItem: (id: PlayingMenuItem['id']) => void;
}

/**
 * The in-game menu: what is being played, the entries and who is playing on
 * the left, tabs (LB / RB) on the right. Input is routed by `dispatchAction`.
 * Mounted while the menu is open, so it always opens on its first tab.
 */
export default function InGameMenu(props: Props) {
  const ownHelp = createMemo(() => hasOwnHelp(props.game, props.started));
  const tabs = createMemo(() =>
    buildPlayingTabs({
      showHelp: props.config.showHelp,
      leaderboard: props.player.enabled && !!props.started?.option.leaderboard,
      showAboutGame: props.config.showAboutGame && props.game !== null,
    }),
  );
  const [chosen, setChosen] = createSignal<PlayingTab | null>(null);
  const tab = createMemo(() => {
    const picked = chosen();
    return picked && tabs().includes(picked) ? picked : (tabs()[0] ?? null);
  });
  const show = (next: PlayingTab) => {
    if (next === tab()) return;
    countUsage('ingame_menu', next);
    setChosen(next);
  };
  // Once per opening: somebody had the game's own instructions in front of them.
  let helpCounted = false;
  createEffect(() => {
    if (helpCounted || tab() !== 'help' || !ownHelp()) return;
    helpCounted = true;
    countGame('game_help', props.game);
  });

  const [scrollable, setScrollable] = createSignal(false);
  let scroller: HTMLDivElement | undefined;
  let content: HTMLDivElement | undefined;

  onMount(() => {
    onCleanup(
      subscribe('playing_tab', (dir) => {
        const all = tabs();
        const current = tab();
        if (!current) return;
        const step = dir === 'next' ? 1 : -1;
        show(all[(all.indexOf(current) + step + all.length) % all.length]);
      }),
    );
    onCleanup(
      subscribe('playing_scroll', (dir) =>
        scroller?.scrollBy({
          top: dir === 'down' ? SCROLL_STEP_PX : -SCROLL_STEP_PX,
          behavior: 'smooth',
        }),
      ),
    );
    if (!scroller || !content || typeof ResizeObserver !== 'function') return;
    const box = scroller;
    const observer = new ResizeObserver(() =>
      setScrollable(box.scrollHeight > box.clientHeight + 1),
    );
    observer.observe(box);
    observer.observe(content);
    onCleanup(() => observer.disconnect());
  });
  createEffect(
    on(
      tab,
      () => {
        if (scroller) scroller.scrollTop = 0;
      },
      { defer: true },
    ),
  );

  return (
    <section class={s.menu} aria-label={t('menu.title')}>
      <Show when={props.game?.backgroundUrl}>
        {(url) => <img class={s.backdrop} src={url()} alt="" />}
      </Show>
      <div class={s.scrim} />

      <aside class={s.side}>
        <Show
          when={props.game?.logoUrl}
          fallback={<h1 class={s.title}>{props.game?.title ?? t('game.fallbackTitle')}</h1>}
        >
          {(logo) => <img class={s.logo} src={logo()} alt={props.game?.title ?? ''} />}
        </Show>

        <Show when={props.game && props.started}>
          {(started) => (
            <StartedWith
              game={props.game as Game}
              started={started()}
              keepsProgress={keepsProgress(props.player)}
            />
          )}
        </Show>

        <nav class={s.items}>
          <For each={props.items}>
            {(item, i) => (
              <button
                type="button"
                class={s.item}
                classList={{
                  [s.focused]: props.selectedIndex === i(),
                  [s.danger]: item.danger,
                }}
                aria-current={props.selectedIndex === i()}
                onClick={() => props.onItem(item.id)}
              >
                <item.icon />
                {item.label}
              </button>
            )}
          </For>
        </nav>

        <Player
          player={props.player}
          gameId={props.game?.id}
          sessionSecs={props.sessionSecs}
          stationSecs={props.stationSecs}
        />
      </aside>

      <Show when={tab()}>
        <div class={s.main}>
          <div class={s.tabs}>
            <Show when={tabs().length > 1}>
              <ControlHint controls="lb" />
            </Show>
            <For each={tabs()}>
              {(each) => (
                <button
                  type="button"
                  class={s.tab}
                  classList={{ [s.active]: tab() === each }}
                  aria-current={tab() === each}
                  onClick={() => show(each)}
                >
                  {TABS[each].icon()}
                  {TABS[each].label()}
                </button>
              )}
            </For>
            <Show when={tabs().length > 1}>
              <ControlHint controls="rb" />
            </Show>
          </div>

          <div class={s.panel}>
            <div
              ref={scroller}
              class={s.scroller}
              classList={{ [s.scrollable]: scrollable() }}
              data-testid="ingame-content"
            >
              <div ref={content}>
                <Switch>
                  <Match when={tab() === 'help'}>
                    <HowToPlay
                      game={props.game}
                      started={props.started}
                      helpHtml={props.helpHtml}
                      generalHelpHtml={props.generalHelpHtml}
                    />
                  </Match>
                  <Match when={tab() === 'leaderboard' && props.started?.option.leaderboard}>
                    {(id) => <Leaderboard id={id()} playerId={props.player.info?.id} />}
                  </Match>
                  <Match when={tab() === 'about' && props.game}>
                    {(game) => <About game={game()} />}
                  </Match>
                </Switch>
              </div>
            </div>
          </div>
        </div>
      </Show>

      <footer class={s.hints}>
        <ControlHint controls={['ls-v', 'dpad-v']} label={t('hints.navigate')} />
        <ControlHint controls="a" label={t('hints.select')} />
        <Show when={scrollable()}>
          <ControlHint controls="rs-v" label={t('hints.scroll')} />
        </Show>
        <ControlHint controls="b" label={t('hints.returnToGame')} />
      </footer>
    </section>
  );
}

/** The launch option the game was started with, and what becomes of the progress. */
function StartedWith(props: { game: Game; started: StartedOption; keepsProgress: boolean }) {
  const option = () => props.started.option;
  // The only option of a game often has no name: there is nothing to tell apart.
  const label = () =>
    option().label || props.game.launchOptions.length > 1
      ? launchOptionLabel(option(), props.started.index)
      : null;
  // What a personal save is, is said below in the launcher's own words.
  const description = () => (option().personalSave ? null : option().description);
  const fate = () => {
    switch (progressFate(props.game, option(), props.keepsProgress)) {
      case 'account':
        return option().personalSave ? t('playing.progressCard') : t('playing.progressAccount');
      case 'shared':
        return t('playing.progressShared');
      case 'lost':
        return t('playing.progressLost');
      default:
        return null;
    }
  };
  return (
    <Show when={label() || description() || fate()}>
      <section class={s.started} data-testid="started-with">
        <Show when={label()}>
          {(text) => (
            <>
              <span class={s.caption}>{t('playing.startedWith')}</span>
              <span class={s.startedLabel}>{text()}</span>
            </>
          )}
        </Show>
        <Show when={description()}>{(text) => <p class={s.startedText}>{text()}</p>}</Show>
        <Show when={fate()}>
          {(text) => (
            <p class={s.fate}>
              <Save />
              {text()}
            </p>
          )}
        </Show>
      </section>
    </Show>
  );
}

/** Who is playing, and for how long. */
function Player(props: {
  player: PlayerUiState;
  gameId: string | undefined;
  sessionSecs: number;
  stationSecs: number;
}) {
  /** The player's own time on the game on every station; null when the platform doesn't say. */
  const overall = createMemo(() => {
    const games = props.player.info ? props.player.stats?.playtimeByGame : null;
    return games && props.gameId ? (games[props.gameId] ?? 0) + props.sessionSecs : null;
  });
  return (
    <section class={s.player} data-testid="ingame-player">
      <Show when={props.player.enabled}>
        <div class={s.who}>
          <Show
            when={props.player.info}
            fallback={
              <>
                <span class={s.guest}>
                  <UserRound />
                </span>
                {t('playing.guest')}
              </>
            }
          >
            {(info) => (
              <>
                <PlayerAvatar player={info()} />
                <span class={s.name}>{info().name}</span>
              </>
            )}
          </Show>
        </div>
      </Show>
      <dl class={s.times}>
        <div>
          <dt>{t('playing.session')}</dt>
          <dd>{formatDuration(props.sessionSecs)}</dd>
        </div>
        <Show
          when={overall() !== null}
          fallback={
            <div>
              <dt>{t('playing.onStation')}</dt>
              <dd>{formatDuration(props.stationSecs)}</dd>
            </div>
          }
        >
          <div>
            <dt>{t('playing.overall')}</dt>
            <dd>{formatDuration(overall() ?? 0)}</dd>
          </div>
        </Show>
      </dl>
    </section>
  );
}

/**
 * The controller first, then the game's `help.md`. The launcher's own help only
 * stands in for a game that says nothing about how to play it.
 */
function HowToPlay(props: {
  game: Game | null;
  started: StartedOption | null;
  helpHtml: string;
  generalHelpHtml: string;
}) {
  const console = createMemo(() =>
    props.game ? playStationConsole(props.game, props.started?.option ?? null) : null,
  );
  const showsController = () => console() !== null || hasControllerLayout(props.game);
  const html = () => {
    if (props.helpHtml.trim()) return props.helpHtml;
    return showsController() ? '' : props.generalHelpHtml;
  };
  return (
    <>
      <Show when={showsController() && props.game}>
        {(game) => (
          <div class={s.controls}>
            <Show when={console()} fallback={<h2 class={s.heading}>{t('help.controls')}</h2>}>
              {(name) => (
                <>
                  <h2 class={s.heading}>{t('playing.consoleTitle', { console: name() })}</h2>
                  <p class={s.lead}>{t('playing.consoleText', { cross: '✕', a: 'A' })}</p>
                </>
              )}
            </Show>
            <ControllerLayout layout={game().controllerLayout} playstation={console() !== null} />
          </div>
        )}
      </Show>
      <Show when={html()}>
        <div class={s.markdown} innerHTML={html()} />
      </Show>
    </>
  );
}

function Leaderboard(props: { id: string; playerId: string | undefined }) {
  // The run just played may be on it by now.
  onMount(clearLeaderboardCache);
  const { page, failed, switchPeriod } = useLeaderboardPage(
    () => props.id,
    () => props.playerId,
  );
  onMount(() => onCleanup(subscribe('leaderboard_input', switchPeriod)));
  return (
    <Show
      when={page()}
      fallback={
        <Show when={failed()}>
          <p class={s.lead}>{t('leaderboard.unavailable')}</p>
        </Show>
      }
    >
      {(p) => (
        <div class={s.board} data-testid="ingame-leaderboard">
          <h2 class={s.heading}>{p().leaderboard.name}</h2>
          <Show when={p().leaderboard.description}>{(text) => <p class={s.lead}>{text()}</p>}</Show>
          <Show when={p().leaderboard.periods.length > 1}>
            <div class={s.periods}>
              <LeaderboardPeriods page={p()} />
              <ControlHint controls="rs-press" />
            </div>
          </Show>
          <LeaderboardTable page={p()} />
        </div>
      )}
    </Show>
  );
}

function About(props: { game: Game }) {
  const credit = () => {
    const { developer, publisher } = props.game;
    return publisher
      ? t('game.developedByPublished', { developer, publisher })
      : t('game.developedBy', { developer });
  };
  const facts = () =>
    [
      t('playing.releasedIn', { year: props.game.releaseDate }),
      t('playing.players', { players: props.game.players }),
      formatCountries(props.game.country),
    ].filter(Boolean);
  return (
    <div class={s.about}>
      <Show when={props.game.coverUrl}>
        {(cover) => <img class={s.cover} src={cover()} alt="" />}
      </Show>
      <div class={s.aboutText}>
        <h2 class={s.heading}>{props.game.title}</h2>
        <p class={s.lead}>{credit()}</p>
        <p class={s.facts}>
          <For each={facts()}>{(fact) => <span>{fact}</span>}</For>
        </p>
        <For each={props.game.description}>{(para) => <p class={s.para}>{para}</p>}</For>
      </div>
    </div>
  );
}
