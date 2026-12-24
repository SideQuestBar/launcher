// SPDX-License-Identifier: GPL-3.0-or-later
/**
 * Central input dispatcher: every keyboard and controller event in the
 * launcher funnels through this function.
 *
 * Pulled out of `App.tsx` so the action matrix can be unit-tested without
 * mounting the SolidJS tree - every dependency is threaded in via the
 * `DispatchContext` parameter.
 *
 * Tests construct a `DispatchContext` with stub accessors and `mock()`'d
 * callbacks, then assert on which callbacks fire for each `(action, view)`
 * input pair. See `dispatchAction.test.ts` for the matrix.
 */

import type { PlayingMenuItem } from '../components/PlayingView';
import { dispatchPanelInput } from '../panelEvents';
import { dispatchPlayingSubViewInput } from '../playingViewEvents';
import { dispatchSettingsInput } from '../settingsEvents';
import { type LauncherActions, type LauncherState, PREVIEW_CATEGORY_ID } from '../store';
import type { ControllerAction, Game, PlayerUiState, PlayingPhase, PlayingSubView } from '../types';
import { dispatch } from './eventBus';
import { type LaunchTile, launchTiles } from './launchTiles';
import { log } from './log';
import { signInFunnel } from './signInFunnel';
import { countUsage } from './usage';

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
  /** True while the confirmation dialog to close or restart the game is visible. */
  closeConfirmActive: () => boolean;
  /** Focus index (0 = Close / Restart game, 1 = Cancel) inside that dialog. */
  closeConfirmFocusIndex: () => number;
  /** True while the in-game "still there?" auto-close prompt is visible. */
  inGameIdlePromptActive: () => boolean;
  /** Focus index (0 = Close Game, 1 = Return to Game) inside the idle prompt. */
  inGameIdleFocusIndex: () => number;
  /** Whether the auto-close countdown is currently ticking. */
  idleCountdownActive: () => boolean;
  /** Index into `playingMenuItems()`. */
  playingMenuIndex: () => number;
  /** Current sub-view inside the playing menu (`null` for the root list). */
  playingSubView: () => PlayingSubView;
  /** Phase of the consolidated playing view. Used by exiting-state guards. */
  playingPhase: () => PlayingPhase;
  /** Highlighted game in the carousel - drives the 'a' (launch) action. */
  currentGame: () => Game | undefined;
  /** Items rendered in the playing menu (varies by `inGameMenu` config). */
  playingMenuItems: () => PlayingMenuItem[];
  /**
   * Whether the info panel's description has nothing left to scroll down.
   * Down only opens the launch-options picker once it does.
   */
  panelAtBottom: () => boolean;

  // ---- setters ------------------------------------------------------------
  setCloseConfirmActive: (v: boolean) => void;
  setCloseConfirmFocusIndex: (i: number) => void;
  setInGameIdlePromptActive: (v: boolean) => void;
  setInGameIdleFocusIndex: (i: number) => void;
  setIdleCountdownActive: (v: boolean) => void;
  setPlayingMenuIndex: (i: number) => void;
  setPlayingSubView: (v: PlayingSubView) => void;

  // ---- callbacks ----------------------------------------------------------
  /**
   * Begin a launch with the given launch option (0-based), either
   * immediately or via the pre-launch countdown.
   */
  /** The current game's launch options on offer in its category (indices); unset: all. */
  shownOptions?: () => number[] | undefined;
  /** `slot`: the signed-in player's memory-card slot for a personal-save option. */
  startLaunchOrCountdown: (game: Game, optionIndex: number, slot?: number | null) => void;
  /** Cancel an in-flight pre-launch countdown. */
  cancelPreLaunch: () => void;
  /** Kill the running game (forced close, with the 30-second fallback). */
  doCloseGame: () => void;
  /** Do what the confirmation dialog asked about: close the game or restart it. */
  confirmClose: () => void;
  /** Resume game window or stay paused after the in-game idle prompt closes. */
  resolveIngameIdlePrompt: (closeGame: boolean) => void;
  /** Send SIGCONT to the game and re-focus its window. */
  returnToGame: () => void;
  /** Run the menu item identified by `id`. */
  handlePlayingMenuItem: (id: PlayingMenuItem['id']) => void;
  /** Advance the konami FSM. Returns `true` on the final 'a' press. */
  advanceKonami: (action: ControllerAction) => boolean;
  /** Opens the easter egg and tells the platform who found it. */
  easterEggFound: () => void;
  /** Open the settings menu directly into a subview (e.g. Y → help). */
  openSettingsAt: (subView: 'help' | 'preferences') => void;
  /** Add or remove `game` from the signed-in player's favourites. */
  toggleFavorite: (game: Game) => void;
  /** Sign the player out (from the player panel). */
  signOutPlayer: () => void;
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

  // NOTE: the idle-slideshow dismissal and the post-dismiss input cooldown
  // are NOT handled here. Both callers (the keyboard handler and the
  // controller listener in App.tsx) have to resolve them before dispatch -
  // the keyboard path additionally needs `preventDefault()` on the wake
  // press - so they own that gate and return before reaching this
  // function. Re-adding a copy here would be dead code that silently
  // drifts from the live one (see `App.test.tsx` for its coverage).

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
          ctx.confirmClose();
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
  if (state.view === 'playing' && state.ingameMenuActive) {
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
        actions.setIngameMenuActive(false);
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
  //  - controller: every action advances konami while no pre-launch
  //    countdown is active. During the countdown only 'b' does, on its way
  //    to cancelling the launch.
  const isNavAction =
    action === 'nav_up' || action === 'nav_down' || action === 'nav_left' || action === 'nav_right';
  const konamiEligible =
    source === 'kb' ? isNavAction : state.launchingGame === null || action === 'b';
  if (konamiEligible && ctx.advanceKonami(action)) {
    ctx.easterEggFound();
    return;
  }

  // Pre-launch countdown: keyboard cancels with Escape (mapped to 'y'),
  // controller cancels with 'b'. All other actions are swallowed.
  if (state.launchingGame !== null) {
    const cancelAction: ControllerAction = source === 'kb' ? 'y' : 'b';
    if (action === cancelAction) ctx.cancelPreLaunch();
    return;
  }

  // Launch-options picker: modal over the carousel. Left/right pick, A
  // launches (or, on a tile that wants a player while nobody is signed in,
  // opens the sign-in panel over the picker), B or up backs out, LB / RB (or a
  // right stick press) switch the leaderboard's period; everything else is swallowed so a stray bumper
  // can't switch the game out from under the open picker.
  if (state.view === 'main' && state.launchPickerOpen) {
    switch (action) {
      case 'nav_left':
        actions.navigateLaunchOption('left');
        break;
      case 'nav_right':
        actions.navigateLaunchOption('right');
        break;
      case 'a': {
        const game = ctx.currentGame();
        const index = state.selectedLaunchOptionIndex;
        const tile = game
          ? launchTiles(game, state.player, ctx.shownOptions?.())[index]
          : undefined;
        if (game && tile) activateLaunchTile(ctx, game, tile);
        else actions.closeLaunchPicker();
        break;
      }
      case 'b':
      case 'nav_up':
        actions.closeLaunchPicker();
        break;
      case 'lb':
        dispatch('leaderboard_input', 'prev');
        break;
      case 'rb':
      case 'rs':
        dispatch('leaderboard_input', 'next');
        break;
    }
    return;
  }

  // Player panel: modal over the carousel. A signs out, B / View close it.
  // Opened to sign in before a launch, X plays as a guest where that's allowed.
  if (state.view === 'account') {
    switch (action) {
      case 'a':
        if (state.player.info) ctx.signOutPlayer();
        break;
      case 'x':
        if (!state.player.info && state.signInToLaunch?.guest) startSignInLaunch(ctx);
        break;
      case 'b':
      case 'view':
      case 'home':
        actions.setView('main');
        break;
    }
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
      else if (state.view === 'main') {
        // Down reads the description first, then continues into the
        // launch options once there's nothing left to scroll.
        if (
          hasLaunchChoice(ctx.currentGame(), state.player, ctx.shownOptions?.()) &&
          ctx.panelAtBottom()
        )
          actions.openLaunchPicker();
        else dispatchPanelInput('scroll_down');
      }
      break;
    case 'lb':
      // Keyboard's existing Tab behaviour navigates categories in any view
      // except settings; controller's lb/rb additionally excludes media.
      if (state.view !== 'settings' && (source === 'kb' || state.view !== 'media'))
        switchCategory(state, () => actions.navigateCategory('prev'));
      break;
    case 'rb':
      if (state.view !== 'settings' && (source === 'kb' || state.view !== 'media'))
        switchCategory(state, () => actions.navigateCategory('next'));
      break;
    case 'a':
      if (state.view === 'settings') {
        dispatchSettingsInput('a');
        break;
      }
      if (state.view === 'main') {
        const game = ctx.currentGame();
        if (!game) break;
        const tiles = launchTiles(game, state.player, ctx.shownOptions?.());
        if (tiles.length > 1) {
          actions.openLaunchPicker();
          break;
        }
        // The one visible tile - not option 0, which may be a hidden
        // personal-save option.
        const tile = tiles[0];
        if (tile) activateLaunchTile(ctx, game, tile);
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
    case 'view':
      if (state.view === 'main' && state.player.enabled) actions.setView('account');
      break;
    case 'rs':
      if (state.view === 'main') dispatch('leaderboard_input', 'next');
      break;
    case 'rt':
      if (state.view !== 'main') break;
      if (!state.player.info) {
        log.info('favourite: trigger ignored - nobody is signed in');
        countUsage('favorite', 'guest');
        break;
      }
      {
        const game = ctx.currentGame();
        // The platform only knows a preview as a draft: it can't be a favourite.
        if (game && !game.preview) ctx.toggleFavorite(game);
      }
      break;
    case 'home':
      // Pause + window raise is handled by Rust (controller.rs) before this
      // event is emitted, so we only need to update frontend state here.
      // Only meaningful from the controller - keyboard never produces 'home'.
      if (state.gameRunning && !state.ingameMenuActive && ctx.playingPhase() !== 'exiting') {
        countUsage('ingame_menu', 'opened');
        actions.setIngameMenuActive(true);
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

/**
 * A on a launch tile: launches it, or opens the sign-in panel - only to
 * sign in (`signIn`), or to start it afterwards (`signInFirst`).
 */
export function activateLaunchTile(
  ctx: Pick<DispatchContext, 'state' | 'actions' | 'startLaunchOrCountdown'>,
  game: Game,
  tile: LaunchTile,
): void {
  const { state, actions } = ctx;
  if (tile.signIn) {
    if (state.player.enabled) actions.setView('account');
    return;
  }
  if (tile.signInFirst) {
    actions.askSignInToLaunch({
      gameId: game.id,
      optionIndex: tile.optionIndex,
      slot: tile.slot,
      guest: tile.signInFirst === 'suggested',
    });
    return;
  }
  actions.closeLaunchPicker();
  ctx.startLaunchOrCountdown(game, tile.optionIndex, tile.slot);
}

/**
 * Starts the launch the sign-in panel was opened for (`signInToLaunch`):
 * once the player signed in, or as a guest. Closes the panel either way.
 */
export function startSignInLaunch(
  ctx: Pick<DispatchContext, 'state' | 'actions' | 'startLaunchOrCountdown'>,
): void {
  const { state, actions } = ctx;
  const pending = state.signInToLaunch;
  // Before the panel closes, which would otherwise count as leaving it.
  if (pending && !state.player.info) signInFunnel.guest();
  actions.setView('main');
  if (!pending) return;
  const game = state.games.find((g) => g.id === pending.gameId);
  if (!game) return;
  actions.closeLaunchPicker();
  ctx.startLaunchOrCountdown(game, pending.optionIndex, pending.slot);
}

/**
 * A category switch somebody asked for, with its usage counter. The Preview
 * tab is an admin's and isn't counted.
 */
export function switchCategory(state: LauncherState, change: () => void): void {
  const before = state.selectedCategoryId;
  change();
  const now = state.selectedCategoryId;
  if (now !== before && now !== PREVIEW_CATEGORY_ID) countUsage('category_open', now);
}

/** A game with several picker tiles goes through the picker. */
function hasLaunchChoice(
  game: Game | undefined,
  player: PlayerUiState,
  shown: number[] | undefined,
): boolean {
  return game !== undefined && launchTiles(game, player, shown).length > 1;
}
