// SPDX-License-Identifier: GPL-3.0-or-later
/**
 * Central input dispatcher: every keyboard and controller event in the
 * launcher funnels through this function.
 *
 * Pulled out of `App.tsx` so the action matrix can be unit-tested without
 * mounting the SolidJS tree. The original code was a 260-line nested
 * `switch` inside the `onMount` of `LauncherApp`; this rewrite is the
 * verbatim same logic, just lifted to a module-level export with every
 * dependency threaded in via the `DispatchContext` parameter.
 *
 * Tests construct a `DispatchContext` with stub accessors and `mock()`'d
 * callbacks, then assert on which callbacks fire for each `(action, view)`
 * input pair. See `docs/TEST_PLAN.md` § 3 for the matrix.
 */

import type { PlayingMenuItem } from '../components/PlayingView';
import { dispatchPanelInput } from '../panelEvents';
import { dispatchPlayingSubViewInput } from '../playingViewEvents';
import { dispatchSettingsInput } from '../settingsEvents';
import type { LauncherActions, LauncherState } from '../store';
import type { ControllerAction, Game, PlayingPhase, PlayingSubView } from '../types';

/**
 * Where the action originated.
 *
 * The dispatcher is mostly source-agnostic but a handful of legacy
 * behaviours diverge: the konami sequence is checked differently for
 * keyboard vs. controller, and 'lb'/'rb' are restricted in `media` view
 * for the controller but not for keyboard (which uses Tab / Shift+Tab).
 */
export type InputSource = 'kb' | 'pad';

/**
 * Everything `dispatchAction` reads or calls. Callers (App.tsx in
 * production, test stubs in `bun test`) build this object once per
 * dispatcher invocation.
 *
 * Accessors are functions because most of the inputs are SolidJS signals;
 * passing them as values would force the caller to snapshot every signal
 * at every event, even ones the matched branch doesn't touch.
 */
export interface DispatchContext {
  // ---- reactive state -----------------------------------------------------
  /** Reactive store snapshot. Read fields directly: `ctx.state.gameRunning`. */
  state: LauncherState;
  /** Store actions (carousel/category nav, view changes, etc.). */
  actions: LauncherActions;

  // ---- accessor signals ---------------------------------------------------
  /** True while the close-game confirmation dialog is visible. */
  closeConfirmActive: () => boolean;
  /** Focus index (0 = Close Game, 1 = Cancel) inside the close-game dialog. */
  closeConfirmFocusIndex: () => number;
  /** True while the in-game "still there?" auto-close prompt is visible. */
  inGameIdlePromptActive: () => boolean;
  /** Focus index (0 = Close Game, 1 = Return to Game) inside the idle prompt. */
  inGameIdleFocusIndex: () => number;
  /** Whether the auto-close countdown is currently ticking. */
  idleCountdownActive: () => boolean;
  /** True when the consolidated playing menu (Resume / Settings / …) is open. */
  playingMenuActive: () => boolean;
  /** Index into `playingMenuItems()`. */
  playingMenuIndex: () => number;
  /** Current sub-view inside the playing menu (`null` for the root list). */
  playingSubView: () => PlayingSubView;
  /** Timestamp (ms epoch) of the last idle-overlay dismissal. */
  idleDismissedAt: () => number;
  /** Cooldown window in ms during which post-dismissal input is swallowed. */
  idleDismissCooldownMs: number;
  /** Game id displayed in the IdleOverlay at the moment of dismissal. */
  idleCurrentGameId: () => string | null;
  /** Phase of the consolidated playing view. Used by exiting-state guards. */
  playingPhase: () => PlayingPhase;
  /** Highlighted game in the carousel - drives the 'a' (launch) action. */
  currentGame: () => Game | undefined;
  /** Items rendered in the playing menu (varies by `inGameMenu` config). */
  playingMenuItems: () => PlayingMenuItem[];

  // ---- setters ------------------------------------------------------------
  setIdleDismissedAt: (t: number) => void;
  setLastInputAt: (t: number) => void;
  setCloseConfirmActive: (v: boolean) => void;
  setCloseConfirmFocusIndex: (i: number) => void;
  setInGameIdlePromptActive: (v: boolean) => void;
  setInGameIdleFocusIndex: (i: number) => void;
  setIdleCountdownActive: (v: boolean) => void;
  setPlayingMenuActive: (v: boolean) => void;
  setPlayingMenuIndex: (i: number) => void;
  setPlayingSubView: (v: PlayingSubView) => void;

  // ---- callbacks ----------------------------------------------------------
  /** Begin a launch, either immediately or via the pre-launch countdown. */
  startLaunchOrCountdown: (game: Game) => void;
  /** Cancel an in-flight pre-launch countdown. */
  cancelPreLaunch: () => void;
  /** Kill the running game (forced close, with the 30-second fallback). */
  doCloseGame: () => void;
  /** Resume game window or stay paused after the in-game idle prompt closes. */
  resolveIngameIdlePrompt: (closeGame: boolean) => void;
  /** Send SIGCONT to the game and re-focus its window. */
  returnToGame: () => void;
  /** Run the menu item identified by `id`. */
  handlePlayingMenuItem: (id: PlayingMenuItem['id']) => void;
  /** Advance the konami FSM. Returns `true` on the final 'a' press. */
  advanceKonami: (action: ControllerAction) => boolean;
  /** Open the settings menu directly into a subview (e.g. Y → help). */
  openSettingsAt: (subView: 'help' | 'preferences') => void;
}

/**
 * Compute and apply the side effects for a single input event. Returns
 * void; callers ignore the return value.
 *
 * The function is a thin orchestrator over `ctx.state` and the supplied
 * callbacks. It does not call any DOM or Tauri APIs directly - every
 * reactive read goes through `ctx`, every side effect through a `ctx`
 * callback. That makes it cheap to drive from a unit test.
 */
export function dispatchAction(
  action: ControllerAction,
  source: InputSource,
  ctx: DispatchContext,
): void {
  const { state, actions } = ctx;

  // Idle overlay always wins (after lock, which short-circuits earlier).
  // Any input dismisses it and is otherwise swallowed. We also drop the
  // user back on whichever game was being displayed.
  if (state.idleActive) {
    actions.setIdleActive(false);
    ctx.setIdleDismissedAt(Date.now());
    // Monotonic clock - see App.tsx for why we don't use Date.now() here.
    ctx.setLastInputAt(performance.now());
    const gameId = ctx.idleCurrentGameId();
    if (gameId) actions.selectGameById(gameId);
    return;
  }

  // Post-dismiss cooldown: for `idleDismissCooldownMs` after the
  // slideshow is dismissed, swallow all input so the wake press doesn't
  // accidentally trigger a launcher action.
  if (Date.now() - ctx.idleDismissedAt() < ctx.idleDismissCooldownMs) {
    return;
  }

  // In-game idle prompt: nav_left/right cycle focus, A confirms, B always
  // returns to the game (treats B like the pre-selected "Return to Game").
  // ANY input here also pauses the auto-close countdown - once the user
  // has signalled they're at the cabinet, we stop racing them and let
  // them decide. The countdown only re-arms if they go idle again
  // (handled by the idle interval in App.tsx).
  if (ctx.inGameIdlePromptActive()) {
    if (ctx.idleCountdownActive()) ctx.setIdleCountdownActive(false);
    switch (action) {
      case 'nav_left':
        ctx.setInGameIdleFocusIndex((ctx.inGameIdleFocusIndex() - 1 + 2) % 2);
        break;
      case 'nav_right':
        ctx.setInGameIdleFocusIndex((ctx.inGameIdleFocusIndex() + 1) % 2);
        break;
      case 'a':
        if (ctx.inGameIdleFocusIndex() === 0) {
          // User explicitly picked Close Game on the idle prompt -
          // leave `closedByIdle` false so the post-game flow treats
          // this like any normal user-initiated close (the slideshow
          // doesn't slam on, the input timestamp gets bumped).
          ctx.setInGameIdlePromptActive(false);
          ctx.doCloseGame();
        } else {
          ctx.setInGameIdlePromptActive(false);
          ctx.resolveIngameIdlePrompt(false);
        }
        break;
      case 'b':
      case 'home':
        ctx.setInGameIdlePromptActive(false);
        ctx.resolveIngameIdlePrompt(false);
        break;
    }
    return;
  }

  if (state.view === 'easter-egg') {
    // Only B exits. Everything else (including stick-derived nav_* events
    // from the gilrs polling thread) is swallowed so the user can spin the
    // model freely without accidentally dismissing the overlay.
    if (action === 'b') actions.setView('main');
    return;
  }

  // Close-game confirmation dialog is the top-most modal (controller-only:
  // the keyboard handler short-circuits via the gameRunning gate before reaching here).
  if (ctx.closeConfirmActive()) {
    switch (action) {
      case 'nav_left':
        ctx.setCloseConfirmFocusIndex((ctx.closeConfirmFocusIndex() - 1 + 2) % 2);
        break;
      case 'nav_right':
        ctx.setCloseConfirmFocusIndex((ctx.closeConfirmFocusIndex() + 1) % 2);
        break;
      case 'a':
        if (ctx.closeConfirmFocusIndex() === 0) {
          ctx.setCloseConfirmActive(false);
          ctx.doCloseGame();
        } else {
          ctx.setCloseConfirmActive(false);
        }
        break;
      case 'b':
      case 'home':
        // Treat Guide-while-confirm as cancel - otherwise it would fall
        // through to the catch-all `home` branch below and re-open the
        // in-game menu *behind* the dialog.
        ctx.setCloseConfirmActive(false);
        break;
    }
    return;
  }

  // Consolidated in-game menu: navigate / pick / sub-view nav. Scoped
  // to the playing view so opening settings from the menu hands input
  // to the SettingsMenu's own controller registration.
  if (state.view === 'playing' && state.ingameMenuActive && ctx.playingMenuActive()) {
    // Sub-views (help / about-game): nav_up/nav_down scrolls the
    // markdown body, B/Guide returns to the menu.
    if (ctx.playingSubView() !== null) {
      switch (action) {
        case 'nav_up':
          dispatchPlayingSubViewInput('scroll_up');
          break;
        case 'nav_down':
          dispatchPlayingSubViewInput('scroll_down');
          break;
        case 'b':
        case 'home':
          ctx.setPlayingSubView(null);
          break;
      }
      return;
    }
    const items = ctx.playingMenuItems();
    switch (action) {
      case 'nav_up':
        ctx.setPlayingMenuIndex((ctx.playingMenuIndex() - 1 + items.length) % items.length);
        break;
      case 'nav_down':
        ctx.setPlayingMenuIndex((ctx.playingMenuIndex() + 1) % items.length);
        break;
      case 'a': {
        const item = items[ctx.playingMenuIndex()];
        if (item) ctx.handlePlayingMenuItem(item.id);
        break;
      }
      case 'b':
      case 'home':
        // B / Guide closes the menu and returns to the running game.
        ctx.setPlayingMenuActive(false);
        ctx.setPlayingSubView(null);
        ctx.returnToGame();
        break;
    }
    return;
  }

  // Konami advance. Source-aware to match legacy behaviour:
  //  - keyboard: only nav_* actions advance konami here ('a' and 'b'
  //    literal keys are handled by KB_KONAMI_ONLY before dispatch; Enter,
  //    Space, Escape, Backspace, Tab historically did not advance konami).
  //    Konami is checked even when a pre-launch countdown is active,
  //    matching the original keyboard handler ordering.
  //  - controller: every action advances konami, but only when no
  //    pre-launch countdown is active (matches original ordering).
  const isNavAction =
    action === 'nav_up' || action === 'nav_down' || action === 'nav_left' || action === 'nav_right';
  const konamiEligible =
    source === 'kb' ? isNavAction : state.launchingGame === null || action === 'b';
  if (konamiEligible && ctx.advanceKonami(action)) {
    actions.setView('easter-egg');
    return;
  }

  // Pre-launch countdown: keyboard cancels with Escape (mapped to 'y'),
  // controller cancels with 'b'. All other actions are swallowed.
  if (state.launchingGame !== null) {
    const cancelAction: ControllerAction = source === 'kb' ? 'y' : 'b';
    if (action === cancelAction) ctx.cancelPreLaunch();
    return;
  }

  switch (action) {
    case 'nav_left':
      if (state.view === 'settings') dispatchSettingsInput('nav_left');
      else if (state.view === 'media') actions.navigateScreenshot('up');
      else actions.navigateCarousel('left');
      break;
    case 'nav_right':
      if (state.view === 'settings') dispatchSettingsInput('nav_right');
      else if (state.view === 'media') actions.navigateScreenshot('down');
      else actions.navigateCarousel('right');
      break;
    case 'nav_up':
      if (state.view === 'settings') dispatchSettingsInput('nav_up');
      else if (state.view === 'main') dispatchPanelInput('scroll_up');
      break;
    case 'nav_down':
      if (state.view === 'settings') dispatchSettingsInput('nav_down');
      else if (state.view === 'main') dispatchPanelInput('scroll_down');
      break;
    case 'lb':
      // Keyboard's existing Tab behaviour navigates categories in any view
      // except settings; controller's lb/rb additionally excludes media.
      if (state.view !== 'settings' && (source === 'kb' || state.view !== 'media'))
        actions.navigateCategory('prev');
      break;
    case 'rb':
      if (state.view !== 'settings' && (source === 'kb' || state.view !== 'media'))
        actions.navigateCategory('next');
      break;
    case 'a':
      if (state.view === 'settings') {
        dispatchSettingsInput('a');
        break;
      }
      if (state.view === 'main') {
        const game = ctx.currentGame();
        if (game) ctx.startLaunchOrCountdown(game);
      }
      break;
    case 'b':
      // launchingGame branch above already handled 'b' for the controller.
      if (state.view === 'settings') dispatchSettingsInput('b');
      else if (state.view === 'media') actions.setView('main');
      break;
    case 'x':
      if (state.view === 'settings') dispatchSettingsInput('x');
      else if (state.view === 'media') actions.setView('main');
      else if (state.view === 'main') {
        const game = ctx.currentGame();
        const hasMedia = (game?.screenshotUrls.length ?? 0) > 0;
        if (hasMedia) actions.setView('media');
      }
      break;
    case 'y':
      // Y is the help shortcut: from the main view it opens the menu
      // straight into the help subview; from settings/media it closes
      // back to main so the same button works as a quick "exit".
      if (state.view === 'main') {
        ctx.openSettingsAt('help');
        actions.setView('settings');
      } else if (state.view === 'settings') actions.setView('main');
      else if (state.view === 'media') actions.setView('main');
      break;
    case 'home':
      // Pause + window raise is handled by Rust (controller.rs) before this
      // event is emitted, so we only need to update frontend state here.
      // Only meaningful from the controller - keyboard never produces 'home'.
      if (state.gameRunning && !state.ingameMenuActive && ctx.playingPhase() !== 'exiting') {
        actions.setIngameMenuActive(true);
        ctx.setPlayingMenuActive(true);
        ctx.setPlayingMenuIndex(0);
        ctx.setPlayingSubView(null);
      } else if (!state.gameRunning && state.view === 'main') {
        // Start (and Guide on pads that report it) opens the menu when
        // no game is running, mirroring the convention of Start opening
        // a pause/options menu inside games.
        actions.setView('settings');
      }
      break;
  }
}
