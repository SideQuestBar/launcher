import './App.css';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { marked } from 'marked';
import {
  createEffect,
  createMemo,
  createSignal,
  onCleanup,
  onMount,
  Show,
} from 'solid-js';
import Background from './components/Background';
import BottomBar from './components/BottomBar';
import CenterPanel from './components/CenterPanel';
import EasterEggOverlay from './components/EasterEggOverlay';
import ExitGameDialog from './components/ExitGameDialog';
import GameCarousel from './components/GameCarousel';
import IdleOverlay from './components/IdleOverlay';
import LaunchCountdown from './components/LaunchCountdown';
import LoadingScreen from './components/LoadingScreen';
import LockOverlay from './components/LockOverlay';
import MediaOverlay from './components/MediaOverlay';
import PlayingView, {
  buildMenuItems,
  type PlayingMenuItem,
} from './components/PlayingView';
import SettingsMenu from './components/SettingsMenu';
import TopNotch from './components/TopNotch';
import { t } from './i18n';
import { dispatchMediaInput } from './mediaEvents';
import { dispatchPanelInput } from './panelEvents';
import { dispatchPlayingSubViewInput } from './playingViewEvents';
import {
  dispatchSettingsInput,
  setSettingsInitialSubView,
} from './settingsEvents';
import { LauncherStoreProvider, useLauncherStore } from './store';
import type {
  Category,
  ControllerAction,
  ControllerConnectionPayload,
  ControllerInputPayload,
  Game,
  GameStartedPayload,
  GameStoppedPayload,
  LockChangedPayload,
  OnlyGameChangedPayload,
  PlayingPhase,
  UiConfig,
} from './types';

function preloadImages(games: Game[]): Promise<unknown> {
  const urls = games.flatMap((g) =>
    [g.coverUrl, g.logoUrl, g.backgroundUrl, ...g.screenshotUrls].filter(
      (u): u is string => !!u,
    ),
  );
  return Promise.all(
    urls.map(
      (url) =>
        new Promise<undefined>((resolve) => {
          const img = new Image();
          img.onload = () => resolve(undefined);
          img.onerror = () => resolve(undefined); // resolve even on error — don't block forever
          img.src = url;
        }),
    ),
  );
}

function LauncherApp() {
  const [state, actions] = useLauncherStore();
  const [closingGame, setClosingGame] = createSignal(false);
  const [closeConfirmActive, setCloseConfirmActive] = createSignal(false);
  // 0 = Close Game (danger), 1 = Cancel (pre-selected)
  const [closeConfirmFocusIndex, setCloseConfirmFocusIndex] = createSignal(1);
  const [lastInputAt, setLastInputAt] = createSignal<number>(Date.now());
  // Timestamp of the last idle-dismiss event. For `IDLE_DISMISS_COOLDOWN_MS`
  // after this, all controller and keyboard input is swallowed so the wake
  // press doesn't accidentally launch a game / open settings / etc.
  const [idleDismissedAt, setIdleDismissedAt] = createSignal(0);
  const IDLE_DISMISS_COOLDOWN_MS = 500;
  // In-game idle prompt: shown when no input is received for `idleTimeoutSecs`
  // while a game is running. The prompt brings the launcher back to the
  // foreground and runs an auto-close countdown (`autoCloseCountdownSecs`).
  const [inGameIdlePromptActive, setInGameIdlePromptActive] =
    createSignal(false);
  // 0 = Close Game (danger), 1 = Return to Game (pre-selected)
  const [inGameIdleFocusIndex, setInGameIdleFocusIndex] = createSignal(1);
  // Latched at the moment the in-game idle prompt fires: was the in-game
  // menu already on screen? If so, resolving "Return to Game" must NOT
  // resume the game (the user wants to stay on the paused menu, not be
  // thrown back into gameplay).
  const [idlePromptOpenedOverMenu, setIdlePromptOpenedOverMenu] =
    createSignal(false);
  // Whether the auto-close countdown is currently ticking. The prompt
  // mounts with this `true`; any user input on the prompt flips it to
  // `false` (the dialog stays up but converts to the static unsaved-
  // progress style). If the user goes idle again while the prompt is
  // still up, the idle interval flips this back to `true` to restart the
  // countdown from the configured total.
  const [idleCountdownActive, setIdleCountdownActive] = createSignal(false);
  // Latched when a game close was caused by the in-game idle prompt (either
  // the auto-close countdown firing or the user picking "Close Game" while
  // the prompt was up). When `game_stopped` fires we use this flag to skip
  // the post-game `lastInputAt` bump and re-arm the slideshow immediately.
  const [closedByIdle, setClosedByIdle] = createSignal(false);
  // Timestamp of the most recent `game_started` event. The in-game idle
  // prompt is suppressed for `postLaunchGraceSecs` after this so loading
  // screens don't trip the auto-close.
  const [gameStartedAt, setGameStartedAt] = createSignal(0);
  // In-game menu state (lives inside the `playing` view). When `menuActive`
  // is true the consolidated PlayingView shows the menu list; A/B nav cycles
  // selectedMenuIndex.
  const [playingMenuActive, setPlayingMenuActive] = createSignal(false);
  const [playingMenuIndex, setPlayingMenuIndex] = createSignal(0);
  // Sub-view inside the playing menu: 'help' / 'about-game' / null (root).
  const [playingSubView, setPlayingSubView] = createSignal<
    null | 'help' | 'about-game'
  >(null);
  // Cached general help markdown (rendered once, reused for the
  // playing-view help fallback).
  const [generalHelpHtml, setGeneralHelpHtml] = createSignal('');
  // The id of the game currently being displayed by the IdleOverlay. Updated
  // on every slide change; consumed when the slideshow is dismissed by
  // keyboard or controller input (the direct-click path also passes the id
  // through `onDismiss` for free).
  const [idleCurrentGameId, setIdleCurrentGameId] = createSignal<string | null>(
    null,
  );
  let closeTimeout: ReturnType<typeof setTimeout> | null = null;

  const filteredGames = createMemo(() => {
    if (state.onlyGameId !== null)
      return state.games.filter((g) => g.id === state.onlyGameId);
    return state.games.filter((g) => g.categoryId === state.selectedCategoryId);
  });

  const currentGame = createMemo(
    () => filteredGames()[state.selectedGameIndex],
  );

  const runningGame = createMemo(
    () => state.games.find((g) => g.id === state.runningGameId) ?? null,
  );

  const runningGameTitle = createMemo(
    () => runningGame()?.title ?? t('game.fallbackTitle'),
  );

  const playingPhase = createMemo<PlayingPhase>(() => {
    if (closingGame()) return 'exiting';
    if (state.gameRunning) return 'playing';
    // We arrive in the 'playing' view as soon as `launching` flips on; until
    // game_started fires the phase is 'launching'.
    return 'launching';
  });

  const playingMenuItems = createMemo<PlayingMenuItem[]>(() =>
    buildMenuItems({
      showSettings: state.uiConfig.inGameMenu.showSettings,
      showHelp: state.uiConfig.inGameMenu.showHelp,
      showAboutGame: state.uiConfig.inGameMenu.showAboutGame,
    }),
  );

  // Live ticker driving the in-game menu's playtime line. We tick every
  // second so the user can watch the number climb while paused on the menu;
  // the persisted total is bumped on the backend by `playtime.rs` only on
  // game_stopped, so without this clock the UI would freeze at the
  // pre-session value for the entire session.
  const [nowMs, setNowMs] = createSignal(Date.now());
  createEffect(() => {
    if (!state.gameRunning) return;
    const id = window.setInterval(() => setNowMs(Date.now()), 1000);
    onCleanup(() => window.clearInterval(id));
  });

  /**
   * Current session in seconds — zero when no game is running. Driven by the
   * `nowMs` ticker so it updates live in the menu's playtime line.
   */
  const sessionPlaytimeSecs = createMemo(() => {
    if (!state.gameRunning || gameStartedAt() === 0) return 0;
    const sessionMs = Math.max(0, nowMs() - gameStartedAt());
    return Math.floor(sessionMs / 1000);
  });

  /**
   * Lifetime total in seconds: persisted total carried over from previous
   * sessions PLUS the current session's elapsed time. Reads
   * `state.playtimes`, which is refetched from the backend on game stop.
   */
  const totalPlaytimeSecs = createMemo(() => {
    const target = runningGame() ?? state.launchingGame;
    if (!target) return 0;
    const persisted = state.playtimes[target.id] ?? 0;
    return persisted + sessionPlaytimeSecs();
  });

  // Per-game help markdown. Falls back to the empty string (and the playing
  // view substitutes the general help) when the game doesn't ship its own.
  const perGameHelpHtml = createMemo(() => {
    const g = runningGame();
    const md = (g as Game | null)?.helpMd ?? '';
    if (!md.trim()) return '';
    return marked.parse(md) as string;
  });

  // The launcher view derives from gameRunning / launching / closingGame:
  // any of those puts us in the consolidated `playing` view. We DON'T flip
  // back to `main` here — the original lifecycle (game_stopped → setView)
  // handles the back-transition explicitly. Views that are explicitly opened
  // on top of the playing session (settings, easter-egg, media) are
  // exempted so the user can navigate into them without the effect snapping
  // them straight back to `playing`.
  const VIEW_EXEMPT_FROM_PROMOTE = new Set([
    'playing',
    'settings',
    'easter-egg',
    'media',
  ]);
  createEffect(() => {
    const inGame =
      state.gameRunning || state.launching || closingGame();
    if (inGame && !VIEW_EXEMPT_FROM_PROMOTE.has(state.view)) {
      actions.setView('playing');
    }
  });

  // Notify backend of selected game changes for MQTT state reporting
  createEffect(() => {
    const game = currentGame();
    invoke('notify_selected_game', { gameId: game?.id ?? null }).catch((err) =>
      console.error('notify_selected_game failed:', err),
    );
  });

  // Mirror the slideshow flag onto the MQTT state so external dashboards can
  // distinguish "launcher idle on the menu" from "screensaver is playing".
  createEffect(() => {
    const active = state.idleActive;
    invoke('notify_slideshow_active', { active }).catch((err) =>
      console.error('notify_slideshow_active failed:', err),
    );
  });

  function refetchPlaytimes() {
    invoke<Record<string, number>>('get_playtimes')
      .then((p) => actions.setPlaytimes(p))
      .catch((err) => console.error('get_playtimes failed:', err));
  }

  onMount(async () => {
    try {
      const [games, categories, uiConfig] = await Promise.all([
        invoke<Game[]>('get_games'),
        invoke<Category[]>('get_categories'),
        invoke<UiConfig>('get_ui_config'),
      ]);

      actions.setData(games, categories);
      actions.setUiConfig(uiConfig);
      refetchPlaytimes();
      // Pre-fetch + render the general help markdown once. The in-game menu
      // help screen reuses this when a game doesn't ship a per-game help.
      invoke<string>('get_help_content')
        .then((md) => setGeneralHelpHtml(marked.parse(md) as string))
        .catch((err) => console.error('get_help_content failed:', err));
      await preloadImages(games);
      actions.setView('main');
    } catch (err) {
      console.error('Failed to load launcher data:', err);
    }

    // Shared Konami sequence (keyboard keys are mapped to their controller-action equivalents)
    const KONAMI: ControllerAction[] = [
      'nav_up',
      'nav_up',
      'nav_down',
      'nav_down',
      'nav_left',
      'nav_right',
      'nav_left',
      'nav_right',
      'b',
      'a',
    ];
    let konamiStep = 0;

    function advanceKonami(action: ControllerAction): boolean {
      if (action === KONAMI[konamiStep]) {
        konamiStep++;
        if (konamiStep === KONAMI.length) {
          konamiStep = 0;
          return true;
        }
      } else {
        konamiStep = action === KONAMI[0] ? 1 : 0;
      }
      return false;
    }

    type InputSource = 'kb' | 'pad';

    function startLaunchOrCountdown(game: Game) {
      if (state.uiConfig.launchDelaySecs > 0) {
        actions.setLaunchingGame(game);
        invoke('notify_pre_launching', { gameId: game.id }).catch(
          console.error,
        );
      } else {
        actions.setLaunching(true);
        invoke('launch_game', { id: game.id }).catch((err) =>
          console.error('launch_game failed:', err),
        );
      }
    }

    function cancelPreLaunch() {
      actions.setLaunchingGame(null);
      invoke('cancel_pre_launching').catch(console.error);
    }

    function dispatchAction(
      action: ControllerAction,
      source: InputSource,
    ): void {
      // Idle overlay always wins (after lock, which short-circuits earlier).
      // Any input dismisses it and is otherwise swallowed. We also drop the
      // user back on whichever game was being displayed.
      if (state.idleActive) {
        actions.setIdleActive(false);
        setIdleDismissedAt(Date.now());
        setLastInputAt(Date.now());
        const gameId = idleCurrentGameId();
        if (gameId) actions.selectGameById(gameId);
        return;
      }

      // Post-dismiss cooldown: for IDLE_DISMISS_COOLDOWN_MS after the
      // slideshow is dismissed, swallow all input so the wake press doesn't
      // accidentally trigger a launcher action.
      if (Date.now() - idleDismissedAt() < IDLE_DISMISS_COOLDOWN_MS) {
        return;
      }

      // In-game idle prompt: nav_left/right cycle focus, A confirms, B always
      // returns to the game (treats B like the pre-selected "Return to Game").
      // ANY input here also pauses the auto-close countdown — once the user
      // has signalled they're at the cabinet, we stop racing them and let
      // them decide. The countdown only re-arms if they go idle again
      // (handled by the idle interval above).
      if (inGameIdlePromptActive()) {
        if (idleCountdownActive()) setIdleCountdownActive(false);
        switch (action) {
          case 'nav_left':
            setInGameIdleFocusIndex((inGameIdleFocusIndex() - 1 + 2) % 2);
            break;
          case 'nav_right':
            setInGameIdleFocusIndex((inGameIdleFocusIndex() + 1) % 2);
            break;
          case 'a':
            if (inGameIdleFocusIndex() === 0) {
              // User explicitly picked Close Game on the idle prompt —
              // leave `closedByIdle` false so the post-game flow treats
              // this like any normal user-initiated close (the slideshow
              // doesn't slam on, the input timestamp gets bumped).
              setInGameIdlePromptActive(false);
              doCloseGame();
            } else {
              setInGameIdlePromptActive(false);
              resolveIngameIdlePrompt(false);
            }
            break;
          case 'b':
          case 'home':
            setInGameIdlePromptActive(false);
            resolveIngameIdlePrompt(false);
            break;
        }
        return;
      }

      if (state.view === 'easter-egg') {
        actions.setView('main');
        return;
      }

      // Close-game confirmation dialog is the top-most modal (controller-only:
      // the keyboard handler short-circuits via the gameRunning gate before reaching here).
      if (closeConfirmActive()) {
        switch (action) {
          case 'nav_left':
            setCloseConfirmFocusIndex((closeConfirmFocusIndex() - 1 + 2) % 2);
            break;
          case 'nav_right':
            setCloseConfirmFocusIndex((closeConfirmFocusIndex() + 1) % 2);
            break;
          case 'a':
            if (closeConfirmFocusIndex() === 0) {
              setCloseConfirmActive(false);
              doCloseGame();
            } else {
              setCloseConfirmActive(false);
            }
            break;
          case 'b':
            setCloseConfirmActive(false);
            break;
        }
        return;
      }

      // Consolidated in-game menu: navigate / pick / sub-view nav. Scoped
      // to the playing view so opening settings from the menu hands input
      // to the SettingsMenu's own controller registration.
      if (
        state.view === 'playing' &&
        state.ingameMenuActive &&
        playingMenuActive()
      ) {
        // Sub-views (help / about-game): nav_up/nav_down scrolls the
        // markdown body, B/Guide returns to the menu.
        if (playingSubView() !== null) {
          switch (action) {
            case 'nav_up':
              dispatchPlayingSubViewInput('scroll_up');
              break;
            case 'nav_down':
              dispatchPlayingSubViewInput('scroll_down');
              break;
            case 'b':
            case 'home':
              setPlayingSubView(null);
              break;
          }
          return;
        }
        const items = playingMenuItems();
        switch (action) {
          case 'nav_up':
            setPlayingMenuIndex(
              (playingMenuIndex() - 1 + items.length) % items.length,
            );
            break;
          case 'nav_down':
            setPlayingMenuIndex((playingMenuIndex() + 1) % items.length);
            break;
          case 'a': {
            const item = items[playingMenuIndex()];
            if (item) handlePlayingMenuItem(item.id);
            break;
          }
          case 'b':
          case 'home':
            // B / Guide closes the menu and returns to the running game.
            setPlayingMenuActive(false);
            setPlayingSubView(null);
            returnToGame();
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
        action === 'nav_up' ||
        action === 'nav_down' ||
        action === 'nav_left' ||
        action === 'nav_right';
      const konamiEligible =
        source === 'kb'
          ? isNavAction
          : state.launchingGame === null || action === 'b';
      if (konamiEligible && advanceKonami(action)) {
        actions.setView('easter-egg');
        return;
      }

      // Pre-launch countdown: keyboard cancels with Escape (mapped to 'y'),
      // controller cancels with 'b'. All other actions are swallowed.
      if (state.launchingGame !== null) {
        const cancelAction: ControllerAction = source === 'kb' ? 'y' : 'b';
        if (action === cancelAction) cancelPreLaunch();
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
          if (
            state.view !== 'settings' &&
            (source === 'kb' || state.view !== 'media')
          )
            actions.navigateCategory('prev');
          break;
        case 'rb':
          if (
            state.view !== 'settings' &&
            (source === 'kb' || state.view !== 'media')
          )
            actions.navigateCategory('next');
          break;
        case 'a':
          if (state.view === 'settings') {
            dispatchSettingsInput('a');
            break;
          }
          if (state.view === 'media') {
            dispatchMediaInput('play_pause');
            break;
          }
          if (state.view === 'main') {
            const game = currentGame();
            if (game) startLaunchOrCountdown(game);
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
            const game = currentGame();
            const hasMedia =
              (game?.screenshotUrls.length ?? 0) > 0 ||
              !!game?.trailerYoutubeId;
            if (hasMedia) actions.setView('media');
          }
          break;
        case 'y':
          // Y is the help shortcut: from the main view it opens the menu
          // straight into the help subview; from settings/media it closes
          // back to main so the same button works as a quick "exit".
          if (state.view === 'main') {
            setSettingsInitialSubView('help');
            actions.setView('settings');
          } else if (state.view === 'settings') actions.setView('main');
          else if (state.view === 'media') actions.setView('main');
          break;
        case 'home':
          // Pause + window raise is handled by Rust (controller.rs) before this
          // event is emitted, so we only need to update frontend state here.
          // Only meaningful from the controller — keyboard never produces 'home'.
          if (state.gameRunning && !state.ingameMenuActive && !closingGame()) {
            actions.setIngameMenuActive(true);
            setPlayingMenuActive(true);
            setPlayingMenuIndex(0);
            setPlayingSubView(null);
          } else if (!state.gameRunning && state.view === 'main') {
            // Start (and Guide on pads that report it) opens the menu when
            // no game is running, mirroring the convention of Start opening
            // a pause/options menu inside games.
            actions.setView('settings');
          }
          break;
      }
    }

    // Keyboard → ControllerAction map. Tab is handled separately because key
    // maps can't represent the Shift modifier (Shift+Tab → lb, Tab → rb).
    // 'a' and 'b' lowercase are intentionally absent: they're konami-only on
    // the keyboard and must not trigger the launch / cancel actions.
    const KB_TO_ACTION: Partial<Record<string, ControllerAction>> = {
      ArrowLeft: 'nav_left',
      ArrowRight: 'nav_right',
      ArrowUp: 'nav_up',
      ArrowDown: 'nav_down',
      Enter: 'a',
      ' ': 'x',
      Escape: 'y',
      Backspace: 'b',
    };

    // Keys that don't map to a dispatched action but should still advance the
    // konami sequence (preserves the legacy keyboard behaviour where pressing
    // 'a' / 'b' silently advances konami without launching a game).
    const KB_KONAMI_ONLY: Partial<Record<string, ControllerAction>> = {
      a: 'a',
      b: 'b',
    };

    // Keys whose default browser action must be suppressed (arrow scroll,
    // space scroll, Tab focus traversal).
    const KB_PREVENT_DEFAULT = new Set<string>([
      'ArrowLeft',
      'ArrowRight',
      'ArrowUp',
      'ArrowDown',
      ' ',
    ]);

    const handleKeyDown = (e: KeyboardEvent) => {
      // Bump activity timestamp BEFORE any gating, so even ignored inputs
      // count for the idle-mode timer (matches screensaver behaviour).
      setLastInputAt(Date.now());

      // Idle overlay dismissal: any key dismisses it and is then swallowed.
      // This sits above the easter-egg / lock gates so the screensaver wakes
      // the launcher reliably regardless of what view we left it on. We also
      // start the post-dismiss cooldown so the next keys are ignored, and
      // hand the user the game that was on screen at the moment of dismissal.
      if (state.idleActive) {
        actions.setIdleActive(false);
        setIdleDismissedAt(Date.now());
        const gameId = idleCurrentGameId();
        if (gameId) actions.selectGameById(gameId);
        return;
      }

      // During the post-dismiss cooldown, swallow every key.
      if (Date.now() - idleDismissedAt() < IDLE_DISMISS_COOLDOWN_MS) {
        e.preventDefault();
        return;
      }

      // Any key dismisses the easter-egg overlay (matches legacy behaviour:
      // this gate sat above all other guards in the original handler).
      if (state.view === 'easter-egg') {
        actions.setView('main');
        return;
      }

      if (state.locked) return;
      // During gameplay the launcher has no OS focus — but the in-game idle
      // prompt and the in-game menu overlay both re-focus it, so allow
      // keyboard input through specifically for those overlays.
      if (
        state.gameRunning &&
        !inGameIdlePromptActive() &&
        !state.ingameMenuActive &&
        !closeConfirmActive()
      )
        return;
      if (state.launching) return;
      if (closingGame()) return;

      // Konami-only keys: advance the sequence but don't dispatch as an action.
      const ko = KB_KONAMI_ONLY[e.key];
      if (ko !== undefined) {
        if (advanceKonami(ko)) actions.setView('easter-egg');
        return;
      }

      if (e.code === 'Tab') {
        e.preventDefault();
        e.stopPropagation();
        dispatchAction(e.shiftKey ? 'lb' : 'rb', 'kb');
        return;
      }

      const action = KB_TO_ACTION[e.key];
      if (action === undefined) return;

      if (KB_PREVENT_DEFAULT.has(e.key)) e.preventDefault();
      dispatchAction(action, 'kb');
    };
    window.addEventListener('keydown', handleKeyDown, { capture: true });

    // Controller input
    const unlistenInput = await listen<ControllerInputPayload>(
      'controller_input',
      ({ payload }) => {
        // Bump activity timestamp BEFORE any gating, so even ignored controller
        // inputs reset the idle timer.
        setLastInputAt(Date.now());

        // Idle overlay dismissal: any controller input dismisses it and is
        // then swallowed (acts like a screensaver wake-up press). The
        // cooldown timestamp is set here too so the next inputs are ignored.
        // We also navigate the carousel to whichever game was on screen.
        if (state.idleActive) {
          actions.setIdleActive(false);
          setIdleDismissedAt(Date.now());
          const gameId = idleCurrentGameId();
          if (gameId) actions.selectGameById(gameId);
          return;
        }

        // Post-dismiss cooldown: swallow controller events for a short
        // window after the slideshow is dismissed.
        if (Date.now() - idleDismissedAt() < IDLE_DISMISS_COOLDOWN_MS) {
          return;
        }

        // Ignore inputs when this window isn't focused (e.g. user alt-tabbed, ingame menu is open)
        // Exception: while a game is running the launcher window has no OS focus,
        // but we still need the 'home' action to reach us so the in-game menu can be opened.
        console.debug('[input]', payload.action, {
          hasFocus: document.hasFocus(),
          gameRunning: state.gameRunning,
          ingameMenuActive: state.ingameMenuActive,
          closingGame: closingGame(),
          closeConfirmActive: closeConfirmActive(),
        });

        if (!document.hasFocus() && !state.gameRunning) return;
        if (state.locked) return;
        if (state.launching) return;
        if (closingGame()) return;

        // While a game is running, only 'home' (and the modals it spawns) are
        // meaningful. The dispatcher handles the modal cases internally.
        // The in-game idle prompt is one of those modals — when it's active
        // we want every controller input to reach the dispatcher.
        if (
          state.gameRunning &&
          payload.action !== 'home' &&
          !state.ingameMenuActive &&
          !closeConfirmActive() &&
          !inGameIdlePromptActive()
        )
          return;

        dispatchAction(payload.action, 'pad');
      },
    );

    const unlistenConnected = await listen<ControllerConnectionPayload>(
      'controller_connected',
      () => actions.adjustControllerCount(1),
    );

    const unlistenDisconnected = await listen<ControllerConnectionPayload>(
      'controller_disconnected',
      () => actions.adjustControllerCount(-1),
    );

    // Fetch the count after registering listeners so we don't miss events
    // that fired before the listeners were ready.
    invoke<number>('get_controller_count')
      .then((n) => actions.setControllerCount(n))
      .catch((err) => console.error('get_controller_count failed:', err));

    const unlistenStarted = await listen<GameStartedPayload>(
      'game_started',
      ({ payload }) => {
        actions.setLaunching(false);
        actions.setGameRunning(true, payload.gameId);
        // Start the post-launch grace clock — the in-game idle prompt is
        // suppressed until `postLaunchGraceSecs` have elapsed.
        setGameStartedAt(Date.now());
      },
    );

    const unlistenStopped = await listen<GameStoppedPayload>(
      'game_stopped',
      ({ payload }) => {
        actions.setGameRunning(false);
        actions.setIngameMenuActive(false);
        setPlayingMenuActive(false);
        setPlayingSubView(null);
        setCloseConfirmActive(false);
        setInGameIdlePromptActive(false);
        setIdleCountdownActive(false);
        setIdlePromptOpenedOverMenu(false);
        if (closeTimeout !== null) {
          clearTimeout(closeTimeout);
          closeTimeout = null;
        }
        setClosingGame(false);
        // Reset the session clock so the live playtime memo doesn't carry
        // forward into a subsequent session before `game_started` re-arms it.
        setGameStartedAt(0);
        // Game session is over — the playing view is no longer meaningful.
        // Switch back to the main carousel so the user can pick the next one.
        if (state.view === 'playing') actions.setView('main');

        const wasClosedByIdle = closedByIdle();
        setClosedByIdle(false);
        if (wasClosedByIdle) {
          // The game was just auto-closed by the idle prompt. Skip the input
          // bump (we want the slideshow back immediately) and arm it now —
          // the idle interval would otherwise wait another 2 s tick.
          if (
            state.uiConfig.idleMode.idleTimeoutSecs > 0 &&
            state.games.length > 0 &&
            !state.locked
          ) {
            actions.setIdleActive(true);
          }
        } else {
          // The user just returned from a game session — bump activity so
          // the idle screensaver doesn't immediately swallow their next
          // input.
          setLastInputAt(Date.now());
        }
        refetchPlaytimes();
        if (payload.exitCode !== 0 && payload.exitCode !== null) {
          console.warn(
            `Game '${payload.gameId}' exited with code ${payload.exitCode}`,
          );
        }
      },
    );

    const unlistenLock = await listen<LockChangedPayload>(
      'lock_changed',
      ({ payload }) => {
        actions.setLocked(payload.locked);
      },
    );

    const unlistenOnlyGame = await listen<OnlyGameChangedPayload>(
      'only_game_changed',
      ({ payload }) => {
        actions.setOnlyGameId(payload.onlyGameId);
        if (payload.onlyGameId !== null) actions.setSelectedGameIndex(0);
      },
    );

    // Idle-mode timer: ticks every 2s and decides whether to trigger one of
    // two idle behaviours, both gated by `idleTimeoutSecs`:
    //
    //   1. No game running → fade in the game slideshow (state.idleActive).
    //   2. A game is running → bring the launcher back to the foreground and
    //      show the auto-close prompt (inGameIdlePromptActive()).
    //
    // The same `lastInputAt` signal is used for both — the keyboard /
    // controller listeners bump it before any gating, which means controller
    // events that arrive during gameplay also reset the timer, so an active
    // player never trips the prompt.
    const idleInterval = window.setInterval(() => {
      const cfg = state.uiConfig.idleMode;
      if (cfg.idleTimeoutSecs <= 0) return;
      if (state.locked) return;
      const idleElapsed =
        Date.now() - lastInputAt() > cfg.idleTimeoutSecs * 1000;
      if (!idleElapsed) return;

      // Branch 1: in-game idle prompt.
      //
      // Note: the in-game menu being open does NOT suppress the idle
      // prompt — leaving the launcher idle on the menu is exactly the
      // case where the auto-close is most useful (someone walked away
      // from the cabinet mid-pause). The prompt simply layers on top of
      // the menu; if the user picks "Return to Game" while the menu was
      // already up, the resolution path keeps the game paused so they
      // come back to the menu instead of being thrown into the game.
      if (state.gameRunning) {
        if (closeConfirmActive()) return;
        if (closingGame()) return;

        // Prompt already up. If the user paused the countdown by giving
        // input and has now gone idle for another `idleTimeoutSecs`,
        // re-arm the countdown from the configured total.
        if (inGameIdlePromptActive()) {
          if (!idleCountdownActive()) {
            setIdleCountdownActive(true);
            // Reset focus to "Return to Game" so the danger action isn't
            // sitting on the default selection a second time around.
            setInGameIdleFocusIndex(1);
          }
          return;
        }

        // Post-launch grace period: skip the prompt entirely while the game
        // is in its loading-screen window.
        const graceMs = cfg.postLaunchGraceSecs * 1000;
        const startedAt = gameStartedAt();
        if (startedAt > 0 && Date.now() - startedAt < graceMs) return;
        // Remember whether the menu was already up when the prompt fired
        // so the resolution path can decide whether to resume the game.
        setIdlePromptOpenedOverMenu(state.ingameMenuActive);
        // Pre-select Return to Game (right) so the danger action is never
        // the default — user must explicitly nav_left to close.
        setInGameIdleFocusIndex(1);
        setIdleCountdownActive(true);
        setInGameIdlePromptActive(true);
        invoke('trigger_ingame_idle_prompt').catch(console.error);
        return;
      }

      // Branch 2: slideshow. Disabled entirely in only_game mode — when the
      // station is locked to a single game the screensaver would just show
      // the same slide on repeat, which is worse than nothing.
      if (state.onlyGameId !== null) return;
      if (state.games.length === 0) return;
      if (state.idleActive) return;
      // The launching window (countdown finished, game not yet `started`)
      // is the brief "we're spawning the process" period — slideshow has
      // no business kicking in here, gameRunning is about to flip true.
      if (state.launching) return;
      // Stale flags from a finished session — defensive only; the
      // game_stopped listener clears all of these. If they're still set
      // when no game is running, the user can't recover via the carousel
      // anyway, so we treat them as nothing-to-see.
      if (closeConfirmActive()) return;
      if (closingGame()) return;

      // Auto-dismiss anything sitting on top of the main carousel view so
      // the slideshow shows over a clean home screen. The user has been
      // idle for `idleTimeoutSecs` — whatever modal or alternate view
      // they left up, they're not coming back to it imminently.
      if (state.launchingGame !== null) {
        // Pre-launch countdown: cancel back to the carousel before idling.
        actions.setLaunchingGame(null);
        invoke('cancel_pre_launching').catch(console.error);
      }
      if (
        state.view === 'settings' ||
        state.view === 'media' ||
        state.view === 'easter-egg'
      ) {
        actions.setView('main');
      }

      actions.setIdleActive(true);
    }, 2000);

    onCleanup(() => {
      window.removeEventListener('keydown', handleKeyDown, { capture: true });
      window.clearInterval(idleInterval);
      unlistenInput();
      unlistenConnected();
      unlistenDisconnected();
      unlistenStarted();
      unlistenStopped();
      unlistenLock();
      unlistenOnlyGame();
    });
  });

  const backgroundUrl = createMemo(() => currentGame()?.backgroundUrl ?? '');

  function returnToGame() {
    console.debug('[returnToGame] called');
    actions.setIngameMenuActive(false);
    invoke('close_ingame_menu', { leaveGame: false })
      .then(() => console.debug('[returnToGame] close_ingame_menu resolved'))
      .catch(console.error);
  }

  /**
   * Tell the backend the in-game idle prompt has been dismissed.
   *
   * `closeGame` true → kill the running game (used by the auto-close path
   *  and by the user-confirmed "Close Game" button).
   *
   * `closeGame` false → game stays alive. We only resume the process when
   *  the prompt fired from gameplay; if it fired with the in-game menu
   *  already up, the game must stay paused so the user lands back on the
   *  menu instead of being dropped into the game.
   */
  function resolveIngameIdlePrompt(closeGame: boolean) {
    const resume = closeGame ? false : !idlePromptOpenedOverMenu();
    invoke('resolve_ingame_idle_prompt', { closeGame, resume }).catch(
      console.error,
    );
    setIdlePromptOpenedOverMenu(false);
  }

  function doCloseGame() {
    actions.setIngameMenuActive(false);
    setPlayingMenuActive(false);
    setPlayingSubView(null);
    setClosingGame(true);
    closeTimeout = setTimeout(() => {
      invoke('stop_game').catch(console.error);
    }, 30_000);
    invoke('close_ingame_menu', { leaveGame: true }).catch(console.error);
  }

  /**
   * Handle a selection from the consolidated in-game menu. Items: Resume
   * game, Settings, Help, About game (each individually toggle-able via
   * config), Exit game. Launcher-wide concerns (Restart launcher, Restart
   * PC, Shutdown PC) are intentionally NOT exposed here — they live in the
   * main Settings menu instead.
   */
  function handlePlayingMenuItem(id: PlayingMenuItem['id']) {
    switch (id) {
      case 'resume':
        setPlayingMenuActive(false);
        setPlayingSubView(null);
        returnToGame();
        break;
      case 'settings':
        // From the in-game menu, "Settings" should land directly on the
        // language/volume preferences pane — the user already paused a
        // game; surfacing the full main-menu list (with Help / About /
        // Restart / Shutdown) would be noisy. The SettingsMenu honours
        // the one-shot subview hint and treats the back action as
        // "close all the way out" when it was opened directly into a
        // subview, which is exactly the behaviour we want here.
        setSettingsInitialSubView('preferences');
        actions.setView('settings');
        // Keep the playing-menu state so we can return to it after settings
        // closes. SettingsMenu's close() resets view to 'main', which would
        // wipe the in-game state — but the lifecycle effect that promotes
        // gameRunning back to 'playing' will re-enter cleanly.
        break;
      case 'help':
        setPlayingSubView('help');
        break;
      case 'about':
        setPlayingSubView('about-game');
        break;
      case 'exit':
        setCloseConfirmFocusIndex(1);
        setCloseConfirmActive(true);
        break;
    }
  }

  function doLaunch(gameId: string) {
    invoke('launch_game', { id: gameId }).catch((err) =>
      console.error('launch_game failed:', err),
    );
  }

  return (
    <>
      <Background url={backgroundUrl()} />

      <Show when={state.view === 'loading'}>
        <LoadingScreen />
      </Show>

      {/*
        Background carousel + main UI. Hidden during the entire in-game
        lifecycle (launching / playing / closing) regardless of which
        view the user is on, so when they open Settings or any other
        modal from the in-game menu, the launcher's main UI doesn't bleed
        through behind it. The dark `PlayingView` backdrop covers the
        screen instead, providing visual continuity with the in-game menu.
      */}
      <Show
        when={
          state.view !== 'loading' &&
          !state.gameRunning &&
          !state.launching &&
          !closingGame() &&
          !state.idleActive
        }
      >
        <CenterPanel />
        <GameCarousel />
        <BottomBar />
        <Show when={state.uiConfig.notch?.image || state.uiConfig.notch?.text}>
          <TopNotch
            image={state.uiConfig.notch?.image}
            text={state.uiConfig.notch?.text}
          />
        </Show>
      </Show>

      <Show when={state.view === 'settings'}>
        <SettingsMenu />
      </Show>

      <Show when={state.view === 'media'}>
        <MediaOverlay />
      </Show>

      <Show when={state.launchingGame}>
        {(game) => (
          <LaunchCountdown
            game={game()}
            delaySecs={state.uiConfig.launchDelaySecs}
            onLaunch={() => {
              const id = game().id;
              actions.setLaunchingGame(null);
              actions.setLaunching(true);
              doLaunch(id);
            }}
            onCancel={() => {
              actions.setLaunchingGame(null);
              invoke('cancel_pre_launching').catch(console.error);
            }}
          />
        )}
      </Show>

      {/*
        PlayingView is the canonical in-game backdrop. It's mounted any
        time the launcher is mid-lifecycle for a game (launching / playing
        / closing) regardless of the current `view`, so that opening
        Settings or any other modal layers cleanly on top of the same
        dark backdrop the in-game menu uses. The `view === 'playing'`
        gate is kept as a fallback for the brief window before
        gameRunning is flipped.
      */}
      <Show
        when={
          state.gameRunning ||
          state.launching ||
          closingGame() ||
          state.view === 'playing'
        }
      >
        <PlayingView
          phase={playingPhase()}
          game={runningGame() ?? state.launchingGame ?? currentGame() ?? null}
          totalPlaytimeSecs={totalPlaytimeSecs()}
          sessionPlaytimeSecs={sessionPlaytimeSecs()}
          menuActive={playingMenuActive()}
          selectedMenuIndex={playingMenuIndex()}
          subView={playingSubView()}
          helpHtml={perGameHelpHtml()}
          generalHelpHtml={generalHelpHtml()}
          menuVisibility={{
            showSettings: state.uiConfig.inGameMenu.showSettings,
            showHelp: state.uiConfig.inGameMenu.showHelp,
            showAboutGame: state.uiConfig.inGameMenu.showAboutGame,
          }}
          onMenuItemClicked={handlePlayingMenuItem}
          onBackFromSubView={() => setPlayingSubView(null)}
        />
      </Show>

      {/* Exit confirmation dialog (explicit) — sits over the playing view. */}
      <Show when={closeConfirmActive() && !closingGame()}>
        <ExitGameDialog
          gameTitle={runningGameTitle()}
          variant="exit"
          focusIndex={closeConfirmFocusIndex()}
          cancelLabel={t('hints.cancel')}
          onClose={doCloseGame}
          onCancel={() => setCloseConfirmActive(false)}
        />
      </Show>

      {/*
        In-game idle prompt — same dialog. The countdown is armed when the
        prompt first fires; any input pauses it (the dialog stays mounted
        and shows the static unsaved-progress style). If the user goes idle
        again the idle interval flips `idleCountdownActive` back on, which
        re-runs the dialog's timer effect and starts a fresh countdown
        from `autoCloseCountdownSecs`.
      */}
      <Show when={inGameIdlePromptActive() && !closingGame()}>
        <ExitGameDialog
          gameTitle={runningGameTitle()}
          variant="idle"
          countdownSecs={state.uiConfig.idleMode.autoCloseCountdownSecs}
          countdownActive={idleCountdownActive()}
          focusIndex={inGameIdleFocusIndex()}
          /*
           * "Return to menu" when the in-game menu was already up at the
           * moment the idle prompt fired; "Return to game" when it was
           * triggered straight from gameplay. The resolution path
           * (`resolveIngameIdlePrompt`) already keeps the game paused or
           * resumes it accordingly — this just makes the button label
           * match what actually happens when the user picks it.
           */
          cancelLabel={
            idlePromptOpenedOverMenu()
              ? t('playing.returnToMenu')
              : t('idle.returnToGame')
          }
          /*
           * User-initiated Close Game (mouse click on the danger button OR
           * 'a' on focusIndex=0). They gave input, so we leave
           * `closedByIdle` false and the post-game flow treats this like
           * any normal close — the slideshow won't slam on, and the
           * lastInputAt bump runs so a subsequent input doesn't get
           * swallowed by the slideshow's wake-up cooldown.
           */
          onClose={() => {
            setInGameIdlePromptActive(false);
            setIdleCountdownActive(false);
            doCloseGame();
          }}
          /*
           * Countdown reached zero with no input — the user genuinely
           * walked away. Latch `closedByIdle` so the unlistenStopped
           * handler skips the input-bump and arms the slideshow
           * immediately, exactly the behaviour the auto-close path is
           * designed for.
           */
          onAutoClose={() => {
            setInGameIdlePromptActive(false);
            setIdleCountdownActive(false);
            setClosedByIdle(true);
            doCloseGame();
          }}
          onCancel={() => {
            setInGameIdlePromptActive(false);
            setIdleCountdownActive(false);
            resolveIngameIdlePrompt(false);
          }}
        />
      </Show>

      <Show when={state.view === 'easter-egg'}>
        <EasterEggOverlay />
      </Show>

      <Show when={state.idleActive}>
        <IdleOverlay
          games={state.games}
          categories={state.categories}
          slideDurationSecs={state.uiConfig.idleMode.slideDurationSecs}
          startDelaySecs={state.uiConfig.idleMode.startDelaySecs}
          bottomLabel={state.uiConfig.idleMode.bottomLabel}
          onSlideChange={(gameId) => setIdleCurrentGameId(gameId)}
          onDismiss={(gameId) => {
            actions.setIdleActive(false);
            setIdleDismissedAt(Date.now());
            setLastInputAt(Date.now());
            // Drop the user back on the carousel pointing at whichever game
            // happened to be on screen when they wake the launcher up. This
            // turns the slideshow into a passive discovery surface.
            if (gameId) actions.selectGameById(gameId);
          }}
        />
      </Show>

      <Show when={state.locked}>
        <LockOverlay />
      </Show>
    </>
  );
}

export default function App() {
  return (
    <LauncherStoreProvider>
      <LauncherApp />
    </LauncherStoreProvider>
  );
}
