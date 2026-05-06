import {
  HelpCircle,
  Info,
  LogOut,
  Play,
  Settings as SettingsIcon,
} from 'lucide-solid';
import { marked } from 'marked';
import {
  type Component,
  createMemo,
  For,
  type JSX,
  onCleanup,
  onMount,
  Show,
} from 'solid-js';
import imgGuide from '@/assets/xbox_guide_outline.png';
import { t } from '../i18n';
import type { Game, PlayingPhase } from '../types';
import ControlHint from './ControlHint';
import s from './PlayingView.module.css';

const SUBVIEW_SCROLL_STEP_PX = 160;

export interface PlayingMenuItem {
  id: 'resume' | 'settings' | 'help' | 'about' | 'exit';
  label: string;
  icon: () => JSX.Element;
  danger?: boolean;
}

/**
 * Per-section visibility flags for the in-game menu list. Each defaults to
 * `true`; the consumer (App.tsx) reads them from `state.uiConfig.inGameMenu`
 * and forwards them here so the menu list mirrors the user's config.
 */
export interface PlayingMenuVisibility {
  showSettings: boolean;
  showHelp: boolean;
  showAboutGame: boolean;
}

interface Props {
  phase: PlayingPhase;
  game: Game | null;
  /**
   * Live lifetime playtime in seconds — the persistent total carried over
   * from previous sessions PLUS the elapsed time of the current session.
   * Always rendered when greater than zero; the in-game menu always shows
   * playtime regardless of the `enablePlaytimeTracking` UI flag (which
   * only governs the carousel info panel).
   */
  totalPlaytimeSecs: number;
  /**
   * Current session in seconds — resets to zero when the game process
   * exits and starts ticking again on the next launch. Only rendered when
   * positive.
   */
  sessionPlaytimeSecs: number;
  /** Whether the in-game menu is currently visible (Guide pressed). */
  menuActive: boolean;
  selectedMenuIndex: number;
  /**
   * Optional in-menu sub-view: 'help' or 'about-game' replaces the menu list
   * with the corresponding info pane. `null` shows the menu list.
   */
  subView: null | 'help' | 'about-game';
  /** Per-game help markdown (already rendered) — falls back to general help. */
  helpHtml: string;
  /** General help markdown (already rendered). */
  generalHelpHtml: string;
  /** Per-section visibility flags for the menu list. */
  menuVisibility: PlayingMenuVisibility;
  onMenuItemClicked: (id: PlayingMenuItem['id']) => void;
  onBackFromSubView: () => void;
  /** Setter exposed back to the App so the menu reset on close stays in sync. */
  setSelectedMenuIndex?: (index: number) => void;
}

/**
 * Plain "Xh Ym" / "Ym" / "<1m" duration string. Used for the in-game menu's
 * Total and This-session lines (which wrap this with their own label).
 */
function formatDuration(seconds: number): string {
  if (seconds < 60) return '<1m';
  if (seconds < 3600) {
    const minutes = Math.floor(seconds / 60);
    return `${minutes}m`;
  }
  const hours = Math.floor(seconds / 3600);
  const minutes = Math.floor((seconds % 3600) / 60);
  return minutes > 0 ? `${hours}h ${minutes}m` : `${hours}h`;
}

/**
 * Build the in-game menu list. Resume is always the first item so the user
 * can dismiss the menu with A from the default focus. The optional Settings,
 * Help, and About-game entries can be toggled off via config. Exit game is
 * always last and always visible. System Restart, system Shutdown and
 * "Restart launcher" are intentionally not exposed here — they are
 * launcher-wide concerns and live in the main Settings menu.
 */
export function buildMenuItems(
  visibility: PlayingMenuVisibility,
): PlayingMenuItem[] {
  const items: PlayingMenuItem[] = [
    {
      id: 'resume',
      label: t('playing.resumeGame'),
      icon: () => <Play />,
    },
  ];
  if (visibility.showSettings) {
    items.push({
      id: 'settings',
      label: t('menu.settings'),
      icon: () => <SettingsIcon />,
    });
  }
  if (visibility.showHelp) {
    items.push({
      id: 'help',
      label: t('menu.help'),
      icon: () => <HelpCircle />,
    });
  }
  if (visibility.showAboutGame) {
    items.push({
      id: 'about',
      label: t('playing.aboutGame'),
      icon: () => <Info />,
    });
  }
  items.push({
    id: 'exit',
    label: t('game.closeGameButton'),
    icon: () => <LogOut />,
    danger: true,
  });
  return items;
}

/**
 * Single full-screen view that owns every "a game is in progress" display.
 * Sub-display is driven by `phase`:
 *  - `launching` shows the launching spinner;
 *  - `exiting` shows the closing spinner;
 *  - `playing` shows either the "press Guide" hint or the in-game menu.
 *
 * The actual exit-confirmation and idle-prompt dialogs are layered on top of
 * this view by `App.tsx` (they're modal dialogs, not in-view content).
 */
export default function PlayingView(props: Props) {
  const items = createMemo(() => buildMenuItems(props.menuVisibility));

  // The in-game menu always reflects the live playtime — it's the user's
  // single trustworthy "how long have I been playing?" surface. The
  // `enablePlaytimeTracking` UI flag only governs the info-panel display in
  // the main carousel. Two separate values are rendered: the lifetime total
  // (persisted across launches) and the current session.
  const totalLabel = createMemo(() =>
    props.totalPlaytimeSecs > 0
      ? t('playing.totalPlaytime', {
          duration: formatDuration(props.totalPlaytimeSecs),
        })
      : null,
  );
  const sessionLabel = createMemo(() =>
    props.sessionPlaytimeSecs > 0
      ? t('playing.thisSessionPlaytime', {
          duration: formatDuration(props.sessionPlaytimeSecs),
        })
      : null,
  );

  const titleText = () => props.game?.title ?? t('game.fallbackTitle');

  return (
    <div class={s.overlay}>
      {/* Launching display */}
      <Show when={props.phase === 'launching'}>
        <div class={s.phaseContent}>
          <Title game={props.game} />
          <div class={s.phaseLine}>
            {t('game.launching', { title: titleText() })}
          </div>
          <div class={s.dots}>
            <span />
            <span />
            <span />
          </div>
        </div>
      </Show>

      {/* Exiting display */}
      <Show when={props.phase === 'exiting'}>
        <div class={s.phaseContent}>
          <div class={s.phaseLine}>
            {t('game.closing', { title: titleText() })}
          </div>
          <div class={s.dots}>
            <span />
            <span />
            <span />
          </div>
        </div>
      </Show>

      {/* Playing display: a single shared island whose drawer rolls down
          to reveal the menu options when `menuActive` flips on. The header
          (label + title + playtime) is shared across both states so the
          transition between "game running" and "menu open" is just the
          drawer animation — nothing in the header moves. */}
      <Show when={props.phase === 'playing'}>
        <Show
          when={props.subView === null}
          fallback={
            <SubView
              kind={props.subView}
              helpHtml={props.helpHtml}
              generalHelpHtml={props.generalHelpHtml}
              game={props.game}
              totalLabel={totalLabel()}
              sessionLabel={sessionLabel()}
              onBack={props.onBackFromSubView}
            />
          }
        >
          <div
            class={s.island}
            classList={{ [s.islandExpanded]: props.menuActive }}
          >
            <div class={s.label}>{t('game.currentlyPlaying')}</div>
            <Title game={props.game} large />

            <div class={s.playtimeBlock}>
              <Show when={totalLabel()}>
                {(label) => <div class={s.playtime}>{label()}</div>}
              </Show>
              <Show when={sessionLabel()}>
                {(label) => (
                  <div class={s.playtimeSession}>{label()}</div>
                )}
              </Show>
            </div>

            {/* Guide hint — visible when the menu is closed; fades out as
                the drawer rolls down so the two states crossfade rather
                than pop. */}
            <div
              class={s.guideHint}
              classList={{ [s.guideHintHidden]: props.menuActive }}
              aria-hidden={props.menuActive}
            >
              <img class={s.guideIcon} src={imgGuide} alt="Guide" />
              {t('game.pressGuideToOpenMenu')}
            </div>

            {/* Drawer: rolls open downward when the menu activates and
                rolls back up on close. Buttons inside additionally slide
                in from above with a small stagger so the animation reads
                as the menu options unrolling rather than a flat resize. */}
            <div
              class={s.drawer}
              classList={{ [s.drawerOpen]: props.menuActive }}
              aria-hidden={!props.menuActive}
            >
              <div class={s.drawerInner}>
                <div class={s.menuList}>
                  <For each={items()}>
                    {(item, idx) => (
                      <button
                        type="button"
                        tabIndex={props.menuActive ? 0 : -1}
                        class={s.menuItem}
                        classList={{
                          [s.menuItemFocused]:
                            props.selectedMenuIndex === idx(),
                          [s.menuItemDanger]: item.danger,
                        }}
                        // String form rather than the object form because
                        // SolidJS's CSSProperties type doesn't include a
                        // catch-all for custom CSS properties on every
                        // version, and `style` accepts a raw string anyway.
                        style={`--menu-item-index: ${idx()};`}
                        onClick={() => props.onMenuItemClicked(item.id)}
                      >
                        <span class={s.menuIcon}>
                          <item.icon />
                        </span>
                        {item.label}
                      </button>
                    )}
                  </For>
                </div>

                <div class={s.hints}>
                  <ControlHint
                    controls={['ls-v', 'dpad-v']}
                    label={t('hints.navigate')}
                  />
                  <ControlHint controls="a" label={t('hints.select')} />
                  <ControlHint
                    controls="b"
                    label={t('hints.returnToGame')}
                  />
                </div>
              </div>
            </div>
          </div>
        </Show>
      </Show>
    </div>
  );
}

interface TitleProps {
  game: Game | null;
  large?: boolean;
}

const Title: Component<TitleProps> = (props) => (
  <div class={s.titleBlock}>
    <Show when={props.game?.logoUrl}>
      {(logo) => (
        <img class={s.logo} src={logo()} alt={props.game?.title ?? ''} />
      )}
    </Show>
    <div
      class={s.title}
      classList={{ [s.titleLarge]: props.large }}
    >
      {t('playing.playingTitle', {
        title: props.game?.title ?? t('game.fallbackTitle'),
      })}
    </div>
  </div>
);

interface SubViewProps {
  kind: 'help' | 'about-game' | null;
  helpHtml: string;
  generalHelpHtml: string;
  game: Game | null;
  /** Pre-formatted "Total: Xh Ym" string. */
  totalLabel: string | null;
  /** Pre-formatted "This session: Xm" string. */
  sessionLabel: string | null;
  onBack: () => void;
}

const SubView: Component<SubViewProps> = (props) => {
  // Help: prefer per-game help if available, otherwise show the general help
  // text bundled with the launcher.
  const helpHtmlToShow = () =>
    props.helpHtml.trim().length > 0 ? props.helpHtml : props.generalHelpHtml;

  // The scroll target depends on which kind we render: for help it's the
  // markdown div directly; for about-game it's the AboutGame's outer
  // wrapper. We capture the scroll element with a small ref-setter shared
  // by both renders.
  let scrollRef: HTMLDivElement | undefined;
  const setScrollRef = (el: HTMLDivElement) => {
    scrollRef = el;
  };

  onMount(() => {
    // Listen on `window` so App.tsx can bridge controller / keyboard input
    // here without needing a ref. The handler is registered for the entire
    // SubView lifetime; it tears down on unmount via onCleanup.
    const handler = (e: Event) => {
      if (!scrollRef) return;
      const detail = (e as CustomEvent<{ action: string }>).detail;
      if (detail.action === 'scroll_up') {
        scrollRef.scrollBy({ top: -SUBVIEW_SCROLL_STEP_PX, behavior: 'smooth' });
      } else if (detail.action === 'scroll_down') {
        scrollRef.scrollBy({ top: SUBVIEW_SCROLL_STEP_PX, behavior: 'smooth' });
      }
    };
    window.addEventListener('playing_subview_input', handler);
    onCleanup(() =>
      window.removeEventListener('playing_subview_input', handler),
    );
  });

  return (
    <div class={s.subPanel}>
      <div class={s.subHeader}>
        <button type="button" class={s.backBtn} onClick={props.onBack}>
          ←
        </button>
        <span class={s.subTitle}>
          <Show
            when={props.kind === 'help'}
            fallback={t('playing.aboutGame')}
          >
            {t('help.title')}
          </Show>
        </span>
      </div>

      <Show when={props.kind === 'help'}>
        <div
          ref={setScrollRef}
          class={s.markdownBody}
          innerHTML={helpHtmlToShow()}
        />
      </Show>

      <Show when={props.kind === 'about-game' && props.game}>
        {(game) => (
          <AboutGame
            ref={setScrollRef}
            game={game()}
            totalLabel={props.totalLabel}
            sessionLabel={props.sessionLabel}
          />
        )}
      </Show>

      <div class={s.hints}>
        <ControlHint
          controls={['ls-v', 'dpad-v']}
          label={t('hints.scroll')}
        />
        <ControlHint controls="b" label={t('hints.back')} />
      </div>
    </div>
  );
};

interface AboutGameProps {
  game: Game;
  totalLabel: string | null;
  sessionLabel: string | null;
  /** Forwarded to the outer scroll container so App.tsx can drive scroll. */
  ref?: (el: HTMLDivElement) => void;
}

const AboutGame: Component<AboutGameProps> = (props) => {
  const credit = () => {
    const g = props.game;
    return g.publisher
      ? t('game.developedByPublished', {
          developer: g.developer,
          publisher: g.publisher,
        })
      : t('game.developedBy', { developer: g.developer });
  };

  const descriptionHtml = () => {
    const text = props.game.description.join('\n\n');
    return marked.parse(text) as string;
  };

  return (
    <div ref={props.ref} class={s.markdownBody}>
      <h1>{props.game.title}</h1>
      <p>
        <em>{credit()}</em>
      </p>
      <p>
        {t('playing.releasedIn', { year: props.game.releaseDate })} ·{' '}
        {t('playing.players', { players: props.game.players })}
      </p>
      <Show when={props.totalLabel || props.sessionLabel}>
        <p>
          <Show when={props.totalLabel}>
            {(label) => <strong>{label()}</strong>}
          </Show>
          <Show when={props.totalLabel && props.sessionLabel}>
            {' · '}
          </Show>
          <Show when={props.sessionLabel}>
            {(label) => <span>{label()}</span>}
          </Show>
        </p>
      </Show>
      <Show when={props.game.description.length > 0}>
        {/* biome-ignore lint/security/noDangerouslySetInnerHtml: trusted markdown from config.yaml */}
        <div innerHTML={descriptionHtml()} />
      </Show>
    </div>
  );
};
