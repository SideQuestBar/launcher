// SPDX-License-Identifier: GPL-3.0-or-later
import './App.css';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import {
  batch,
  createEffect,
  createMemo,
  createSignal,
  lazy,
  on,
  onCleanup,
  onMount,
  Show,
  untrack,
} from 'solid-js';
import AccountPanel from './components/AccountPanel';
import Background from './components/Background';
import BottomBar from './components/BottomBar';
import CenterPanel from './components/CenterPanel';
import ExitGameDialog from './components/ExitGameDialog';
import GameCarousel from './components/GameCarousel';
import IdleOverlay from './components/IdleOverlay';
import LaunchCountdown from './components/LaunchCountdown';
import LaunchOptionsPicker, {
  launchOptionLabel,
  personalSlotLabel,
} from './components/LaunchOptionsPicker';
import LoadingScreen from './components/LoadingScreen';
import LockOverlay from './components/LockOverlay';
import MediaOverlay from './components/MediaOverlay';
import PlayerBadge from './components/PlayerBadge';
import PlayerNotice from './components/PlayerNotice';
import PlayingView, {
  buildMenuItems,
  type PlayingMenuItem,
  type PlayingMenuVisibility,
} from './components/PlayingView';
import SettingsMenu from './components/SettingsMenu';
import TopNotch from './components/TopNotch';
import { useControllerCount } from './hooks/useControllerCount';
import { useGameLifecycle } from './hooks/useGameLifecycle';
import { useHelpContent } from './hooks/useHelpContent';
import { useIdleController } from './hooks/useIdleController';
import { useMqttStateListeners } from './hooks/useMqttStateListeners';
import { showPlayerNotice, signOutPlayer, toggleFavorite, usePlayer } from './hooks/usePlayer';
import { usePlaytime } from './hooks/usePlaytime';
import { t } from './i18n';
import {
  activateLaunchTile,
  type DispatchContext,
  dispatchAction,
  startSignInLaunch,
} from './lib/dispatchAction';
import { hasSameLaunchOptions } from './lib/launchTiles';
import { createLibraryReloader } from './lib/libraryReload';
import { log, logError } from './lib/log';
import { renderMarkdown } from './lib/markdown';
import { resolveGameAssetUrls, resolveUiConfigAssetUrls, tileImageUrl } from './lib/media';
import { describeActivity } from './lib/uiActivity';
import { addUsage, countGame, countUsage } from './lib/usage';
import { createVisitTracker } from './lib/visits';
import { isPanelScrolledToBottom } from './panelEvents';
import { setSettingsInitialSubView } from './settingsEvents';
import { LauncherStoreProvider, slideshowGames, useLauncherStore } from './store';
import type {
  Category,
  ControllerAction,
  ControllerInputPayload,
  Game,
  LauncherError,
  PlayingPhase,
  PlayingSubView,
  UiConfig,
} from './types';

// Lazy-loaded: pulls in Three.js + the GLB only when the easter egg fires.
const EasterEggOverlay = lazy(() => import('./components/EasterEggOverlay'));

// ---------------------------------------------------------------------------
// Tunable timing constants
// ---------------------------------------------------------------------------

/**
 * Window after the idle slideshow is dismissed during which all controller /
 * keyboard input is swallowed. Prevents the wake press from doubling as a
 * game launch / menu open. Tuned by feel - 500 ms covers a fast double-press
 * on a healthy controller without feeling laggy.
 */
const IDLE_DISMISS_COOLDOWN_MS = 500;

/**
 * Hard upper bound on how long `doCloseGame` waits for the backend to report
 * `game_stopped` before falling back to a forced `stop_game`. The backend
 * normally emits within hundreds of ms of `kill -9`; this fallback is purely
 * a defence against a stuck process tree.
 */
const FORCE_CLOSE_TIMEOUT_MS = 30_000;

/**
 * Hard upper bound on the boot-time media preload. `onerror` covers a
 * host that refuses the request, but a remote media host that accepts the
 * connection and then never answers fires neither event - and the cabinet
 * is expected to boot unattended, so the loading screen must not be able
 * to outlive this. Whatever hasn't decoded by then simply pops in later.
 */
const PRELOAD_TIMEOUT_MS = 10_000;

/**
 * How often the page tells the backend it is alive. The backend restarts the
 * launcher when these stop while it is on screen (`webview_watchdog.rs`): a
 * crashed or hung web process otherwise leaves a frozen picture forever.
 */
const HEARTBEAT_MS = 5_000;

/** A game selected for this long was looked at (the `game_view` counter). */
const GAME_VIEW_MS = 3_000;

export function preloadImages(games: Game[], timeoutMs = PRELOAD_TIMEOUT_MS): Promise<unknown> {
  // Tiles show a scaled copy of the cover and of the launch-option images
  // (`tileImageUrl`); asking for them here has the backend make the copies
  // behind the loading screen instead of on the first scroll.
  const urls = new Set(
    games.flatMap((g) =>
      [
        g.coverUrl,
        g.coverUrl && tileImageUrl(g.coverUrl),
        g.logoUrl,
        g.backgroundUrl,
        ...g.screenshotUrls,
        ...g.launchOptions.map((o) => o.imageUrl && tileImageUrl(o.imageUrl)),
      ].filter((u): u is string => !!u),
    ),
  );
  const all = Promise.all(
    [...urls].map(
      (url) =>
        new Promise<undefined>((resolve) => {
          const img = new Image();
          img.onload = () => resolve(undefined);
          img.onerror = () => resolve(undefined); // resolve even on error - don't block forever
          img.src = url;
        }),
    ),
  );
  let timer: ReturnType<typeof setTimeout> | undefined;
  const bound = new Promise<undefined>((resolve) => {
    timer = setTimeout(() => {
      log.warn(`Media preload timed out after ${timeoutMs} ms - booting anyway`);
      resolve(undefined);
    }, timeoutMs);
  });
  return Promise.race([all, bound]).finally(() => clearTimeout(timer));
}

function LauncherApp() {
  const [state, actions] = useLauncherStore();
  const [closingGame, setClosingGame] = createSignal(false);
  const [closeConfirmActive, setCloseConfirmActive] = createSignal(false);
  // Whether that dialog is about closing the game or about restarting it.
  const [closeConfirmKind, setCloseConfirmKind] = createSignal<'exit' | 'restart'>('exit');
  // 0 = Close / Restart game (danger), 1 = Cancel (pre-selected)
  const [closeConfirmFocusIndex, setCloseConfirmFocusIndex] = createSignal(1);
  // Monotonic clock for idle-detection. `performance.now()` (and not `Date.now()`)
  // because an NTP step backwards mid-session would otherwise make the idle
  // delta negative and the slideshow / in-game prompt would never fire until
  // the next user input bumped the signal back into range.
  const [lastInputAt, setLastInputAt] = createSignal<number>(performance.now());
  // Timestamp of the last idle-dismiss event, on the same monotonic clock
  // as `lastInputAt` and for the same reason. For `IDLE_DISMISS_COOLDOWN_MS`
  // after this, all controller and keyboard input is swallowed so the wake
  // press doesn't accidentally launch a game / open settings / etc.
  const [idleDismissedAt, setIdleDismissedAt] = createSignal(0);
  const withinIdleDismissCooldown = () =>
    idleDismissedAt() > 0 && performance.now() - idleDismissedAt() < IDLE_DISMISS_COOLDOWN_MS;
  // In-game idle prompt: shown when no input is received for `idleTimeoutSecs`
  // while a game is running. The prompt brings the launcher back to the
  // foreground and runs an auto-close countdown (`autoCloseCountdownSecs`).
  const [inGameIdlePromptActive, setInGameIdlePromptActive] = createSignal(false);
  // 0 = Close Game (danger), 1 = Return to Game (pre-selected)
  const [inGameIdleFocusIndex, setInGameIdleFocusIndex] = createSignal(1);
  // Latched at the moment the in-game idle prompt fires: was the in-game
  // menu already on screen? If so, resolving "Return to Game" must NOT
  // resume the game (the user wants to stay on the paused menu, not be
  // thrown back into gameplay).
  const [idlePromptOpenedOverMenu, setIdlePromptOpenedOverMenu] = createSignal(false);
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
  // Monotonic timestamp of the most recent `game_started` event (0 = no
  // session). The in-game idle prompt is suppressed for
  // `postLaunchGraceSecs` after this so loading screens don't trip the
  // auto-close; `usePlaytime` measures the live session from it.
  const [gameStartedAt, setGameStartedAt] = createSignal(0);
  // The running game was started with a `restartable` launch option.
  const [restartable, setRestartable] = createSignal(false);
  // In-game menu state (lives inside the `playing` view). Whether the menu
  // is up is `state.ingameMenuActive` - the single source of truth, in the
  // store, shared with the dispatcher and the backend-driven lifecycle.
  // Only the cursor position and sub-view are local.
  const [playingMenuIndex, setPlayingMenuIndex] = createSignal(0);
  const [playingSubView, setPlayingSubView] = createSignal<PlayingSubView>(null);
  const generalHelpHtml = useHelpContent();
  // The id of the game currently being displayed by the IdleOverlay. Updated
  // on every slide change; consumed when the slideshow is dismissed by
  // keyboard or controller input.
  const [idleCurrentGameId, setIdleCurrentGameId] = createSignal<string | null>(null);
  const [idleCurrentImage, setIdleCurrentImage] = createSignal<string | null>(null);
  let closeTimeout: ReturnType<typeof setTimeout> | null = null;

  const currentGame = actions.currentGame;

  // ---- Usage counters (lib/usage.ts): how often, never who ----------------
  // Whether somebody is at the station, as far as its inputs tell.
  const [visiting, setVisiting] = createSignal(false);
  const visits = createVisitTracker({
    visit: () => countUsage('visit'),
    visitEnd: (outcome) => countUsage('visit_end', outcome),
    inputUsed: (kind) => countUsage('input_used', kind),
    browsed: (seconds) => addUsage('browse_seconds', seconds),
  });
  const inputSeen = (kind: 'gamepad' | 'keyboard' | 'pointer') => {
    visits.input(kind, performance.now());
    if (!visiting()) setVisiting(true);
  };
  createEffect(() => {
    if (!state.idleActive) return;
    untrack(() => visits.slideshowStarted(lastInputAt()));
    setVisiting(false);
  });
  createEffect(
    on(
      () => state.gameRunning,
      (running, was) => {
        if (running) visits.gameStarted(performance.now());
        else if (was) visits.gameEnded(performance.now());
      },
    ),
  );
  // A game counts as looked at once per stay on it: after a few seconds, or
  // sooner when somebody does something with it.
  let viewedGameId: string | null = null;
  const gameViewed = (game: Game | null | undefined) => {
    if (!game || viewedGameId === game.id) return;
    viewedGameId = game.id;
    countGame('game_view', game);
  };
  const currentGameId = createMemo(() => currentGame()?.id);
  createEffect(() => {
    const id = currentGameId();
    const browsing =
      visiting() &&
      state.view === 'main' &&
      !state.gameRunning &&
      !state.launching &&
      !state.idleActive &&
      !state.locked;
    viewedGameId = null;
    if (!id || !browsing) return;
    const timer = setTimeout(() => gameViewed(untrack(currentGame)), GAME_VIEW_MS);
    onCleanup(() => clearTimeout(timer));
  });
  createEffect(
    on(
      () => state.view === 'media',
      (open) => {
        if (!open) return;
        const game = untrack(currentGame);
        gameViewed(game);
        countGame('game_media', game ?? null);
      },
      { defer: true },
    ),
  );
  createEffect(
    on(
      () => state.launchPickerOpen,
      (open) => {
        if (!open) return;
        const game = untrack(currentGame);
        gameViewed(game);
        countGame('game_options', game ?? null);
      },
      { defer: true },
    ),
  );
  // "Exit game?" / "Restart game?": how it was answered is known a moment
  // after it closes, whichever of the two happens first in the code.
  let closeConfirmed = false;
  createEffect(
    on(
      closeConfirmActive,
      (open, was) => {
        if (open || !was) return;
        const dialog = untrack(closeConfirmKind) === 'restart' ? 'restart_dialog' : 'exit_dialog';
        queueMicrotask(() => {
          countUsage(dialog, closeConfirmed ? 'confirmed' : 'cancelled');
          closeConfirmed = false;
        });
      },
      { defer: true },
    ),
  );
  // "Still there?" during a game, the same way.
  let idlePromptAnswer: 'returned' | 'auto_closed' | null = null;
  createEffect(
    on(
      inGameIdlePromptActive,
      (open, was) => {
        if (open) {
          if (!was) {
            idlePromptAnswer = null;
            countUsage('idle_prompt', 'shown');
          }
          return;
        }
        if (!was) return;
        queueMicrotask(() => {
          // Closed without an answer and without the game closing: it ended by itself.
          const answer = idlePromptAnswer ?? (untrack(closingGame) ? 'closed' : null);
          idlePromptAnswer = null;
          if (answer) countUsage('idle_prompt', answer);
        });
      },
      { defer: true },
    ),
  );

  const runningGame = createMemo(
    () => state.games.find((g) => g.id === state.runningGameId) ?? null,
  );

  const runningGameTitle = createMemo(() => runningGame()?.title ?? t('game.fallbackTitle'));

  const playingPhase = createMemo<PlayingPhase>(() => {
    if (closingGame()) return 'exiting';
    if (state.gameRunning) return 'playing';
    // We arrive in the 'playing' view as soon as `launching` flips on; until
    // game_started fires the phase is 'launching'.
    return 'launching';
  });

  const playingMenuVisibility = createMemo<PlayingMenuVisibility>(() => ({
    showRestart: restartable(),
    showSettings: state.uiConfig.inGameMenu.showSettings,
    showHelp: state.uiConfig.inGameMenu.showHelp,
    showAboutGame: state.uiConfig.inGameMenu.showAboutGame,
  }));

  const playingMenuItems = createMemo<PlayingMenuItem[]>(() =>
    buildMenuItems(playingMenuVisibility()),
  );

  const { sessionPlaytimeSecs, totalPlaytimeSecs, endPlaytime } = usePlaytime({
    state,
    gameStartedAt,
    runningGame,
  });

  // Per-game help markdown. Falls back to the empty string (and the playing
  // view substitutes the general help) when the game doesn't ship its own.
  const perGameHelpHtml = createMemo(() => {
    const g = runningGame();
    const md = g?.helpMd ?? '';
    if (!g || !md.trim()) return '';
    return renderMarkdown(md, { gameId: g.id });
  });

  // The launcher view derives from gameRunning / launching / closingGame:
  // any of those puts us in the consolidated `playing` view. We DON'T flip
  // back to `main` here - the original lifecycle (game_stopped → setView)
  // handles the back-transition explicitly. Views that are explicitly opened
  // on top of the playing session (settings, easter-egg, media) are
  // exempted so the user can navigate into them without the effect snapping
  // them straight back to `playing`.
  const VIEW_EXEMPT_FROM_PROMOTE = new Set(['playing', 'settings', 'easter-egg', 'media']);
  createEffect(() => {
    const inGame = state.gameRunning || state.launching || closingGame();
    if (inGame && !VIEW_EXEMPT_FROM_PROMOTE.has(state.view)) {
      actions.setView('playing');
    }
  });

  // Notify backend of selected game changes for MQTT state reporting
  createEffect(() => {
    const game = currentGame();
    invoke('notify_selected_game', { gameId: game?.id ?? null }).catch((err) =>
      logError('notify_selected_game failed', err),
    );
  });

  // The slideshow means nobody is at the cabinet: sign the player out.
  createEffect(() => {
    if (state.idleActive) untrack(() => signOutPlayer(state, 'idle'));
  });

  // Mirror the slideshow flag onto the MQTT state so external dashboards can
  // distinguish "launcher idle on the menu" from "screensaver is playing".
  createEffect(() => {
    const active = state.idleActive;
    invoke('notify_slideshow_active', { active }).catch((err) =>
      logError('notify_slideshow_active failed', err),
    );
  });

  // A page that crashes takes its last words with it: the backend is told of
  // every change right away, for its crash report.
  const activity = createMemo(() =>
    describeActivity(state, currentGame()?.id, {
      gameId: idleCurrentGameId(),
      image: idleCurrentImage(),
    }),
  );
  const beat = () => void invoke('ui_heartbeat', { activity: untrack(activity) }).catch(() => {});
  createEffect(() => {
    activity();
    beat();
  });

  function refetchPlaytimes() {
    invoke<Record<string, number>>('get_playtimes')
      .then((p) => actions.setPlaytimes(p))
      .catch((err) => logError('get_playtimes failed', err));
  }

  /**
   * Wake the launcher from the idle slideshow: hide the overlay, start the
   * post-dismiss input cooldown, and drop the user on the carousel pointing
   * at whichever game was on screen at the moment of dismissal. Shared by
   * the keyboard handler, the controller listener and IdleOverlay's own
   * dismiss path (which passes the slide's game id explicitly).
   */
  function dismissIdleOverlay(gameId: string | null = idleCurrentGameId()) {
    actions.setIdleActive(false);
    setIdleDismissedAt(performance.now());
    setLastInputAt(performance.now());
    if (gameId) actions.selectGameById(gameId);
  }

  onMount(() => {
    // onCleanup must be registered synchronously - after the first await
    // SolidJS has lost the reactive owner and the cleanup would never run
    // (see the same hazard documented in SettingsMenu.tsx). Each listener /
    // interval pushes its teardown as it is created; if the component is
    // disposed while an awaited registration is still in flight, `register`
    // tears it down immediately instead.
    const cleanups: (() => void)[] = [];
    let disposed = false;
    onCleanup(() => {
      disposed = true;
      for (const f of cleanups) f();
      if (closeTimeout !== null) {
        clearTimeout(closeTimeout);
        closeTimeout = null;
      }
    });
    const register = (cleanup: () => void) => {
      if (disposed) cleanup();
      else cleanups.push(cleanup);
    };

    const heartbeat = window.setInterval(beat, HEARTBEAT_MS);
    register(() => window.clearInterval(heartbeat));

    /**
     * Register one input/event source, isolating its failure.
     *
     * Every registration below is an `await listen(...)` round-trip to the
     * Tauri backend. A single rejection used to abort the whole init IIFE:
     * the launcher would render the carousel and then silently ignore all
     * controller input, with nothing in the log to say why. Each step now
     * fails on its own and the rest still come up.
     */
    const registerStep = async (label: string, run: () => Promise<() => void>) => {
      try {
        register(await run());
      } catch (err) {
        logError(`Failed to register ${label}`, err);
      }
    };

    void (async () => {
      // Games added, changed or removed while the launcher runs: a package
      // copied into the games folder or a deployment remote management
      // applied. The new artwork loads before the carousel shows it.
      const libraryReloader = createLibraryReloader(async () => {
        const [rawGames, categories] = await Promise.all([
          invoke<Game[]>('get_games'),
          invoke<Category[]>('get_categories'),
        ]);
        const games = rawGames.map((g) => resolveGameAssetUrls(g));
        const cancelOutdatedLaunch = () => {
          const game = state.launchingGame;
          if (game && !hasSameLaunchOptions(games, game)) cancelPreLaunch();
        };
        cancelOutdatedLaunch();
        await preloadImages(games);
        cancelOutdatedLaunch();
        // The first load failed: this one takes its place.
        if (state.view === 'loading') {
          actions.setData(games, categories);
          actions.setView('main');
        } else actions.reloadData(games, categories);
      });
      await registerStep('library listener', () =>
        listen('library_changed', () => libraryReloader.request()),
      );

      try {
        const [rawGames, categories, rawUiConfig] = await Promise.all([
          invoke<Game[]>('get_games'),
          invoke<Category[]>('get_categories'),
          invoke<UiConfig>('get_ui_config'),
        ]);
        const games = rawGames.map((g) => resolveGameAssetUrls(g));
        const uiConfig = resolveUiConfigAssetUrls(rawUiConfig);

        // UI config first: it sets the language the implicit "All games"
        // tab label is rendered in.
        actions.setUiConfig(uiConfig);
        actions.setData(games, categories);
        refetchPlaytimes();
        await preloadImages(games);
        actions.setView('main');
      } catch (err) {
        logError('Failed to load launcher data', err);
      } finally {
        libraryReloader.start();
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

      // Entering the code, which the platform may reward; an admin's
      // `cmd/easter_egg` only opens the view.
      function easterEggFound() {
        countUsage('easter_egg');
        actions.setView('easter-egg');
        invoke('easter_egg_found').catch((err) => logError('easter_egg_found failed', err));
      }

      function cancelPreLaunch() {
        actions.setLaunchingGame(null);
        invoke('cancel_pre_launching').catch((err) => logError('cancel_pre_launching failed', err));
      }

      // Build the dispatcher context once and reuse for every input event.
      // The accessors close over the LauncherApp signals; the callbacks
      // close over the in-onMount and module-level helpers above. Keeping
      // the heavy dispatch logic in `lib/dispatchAction.ts` lets unit tests
      // drive it with mock callbacks.
      const dispatchCtx: DispatchContext = {
        state,
        actions,
        closeConfirmActive,
        closeConfirmFocusIndex,
        inGameIdlePromptActive,
        inGameIdleFocusIndex,
        idleCountdownActive,
        playingMenuIndex,
        playingSubView,
        playingPhase,
        currentGame,
        shownOptions: actions.currentShownOptions,
        playingMenuItems,
        panelAtBottom: isPanelScrolledToBottom,
        setCloseConfirmActive,
        setCloseConfirmFocusIndex,
        setInGameIdlePromptActive,
        setInGameIdleFocusIndex,
        setIdleCountdownActive,
        setPlayingMenuIndex,
        setPlayingSubView,
        startLaunchOrCountdown,
        cancelPreLaunch: () => {
          countGame('launch_cancel', state.launchingGame);
          cancelPreLaunch();
        },
        doCloseGame,
        confirmClose,
        resolveIngameIdlePrompt,
        returnToGame,
        handlePlayingMenuItem,
        advanceKonami,
        easterEggFound,
        openSettingsAt: setSettingsInitialSubView,
        toggleFavorite: (game) => void toggleFavorite(state, actions, game.id),
        signOutPlayer: () => signOutPlayer(state, 'user'),
      };

      const dispatch = (action: ControllerAction, source: 'kb' | 'pad') =>
        dispatchAction(action, source, dispatchCtx);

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
        p: 'view',
        f: 'rt',
        l: 'rs',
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
        // Lock is the most-restrictive gate: when the launcher is locked
        // we want absolutely no input to be observable - not idle dismiss,
        // not easter-egg dismiss, not the lastInputAt bump (which could
        // mask "lock fired while user happened to be pressing keys" as a
        // valid wake event). Just drop the event entirely.
        if (state.locked) {
          e.preventDefault();
          return;
        }

        // Bump activity timestamp BEFORE any gating, so even ignored inputs
        // count for the idle-mode timer (matches screensaver behaviour).
        setLastInputAt(performance.now());
        inputSeen('keyboard');

        // Idle overlay dismissal: any key dismisses it and is then swallowed.
        // This sits above the easter-egg gate so the screensaver wakes the
        // launcher reliably regardless of what view we left it on. We also
        // start the post-dismiss cooldown so the next keys are ignored, and
        // hand the user the game that was on screen at the moment of dismissal.
        if (state.idleActive) {
          e.preventDefault();
          dismissIdleOverlay();
          return;
        }

        if (withinIdleDismissCooldown()) {
          e.preventDefault();
          return;
        }

        // Easter-egg overlay: only Escape/Backspace (the keyboard equivalent
        // of B) dismisses. Every other key is swallowed so accidental
        // presses don't kick the user out while they're rotating the model.
        if (state.view === 'easter-egg') {
          if (e.key === 'Escape' || e.key === 'Backspace') {
            actions.setView('main');
          }
          e.preventDefault();
          return;
        }

        // During gameplay the launcher has no OS focus - but the in-game idle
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

        // SettingsMenu owns the keyboard while it is open: it registers its
        // own capture-phase keydown listener covering every key it handles.
        // Dispatching here too would double-fire each action (both listeners
        // sit on `window` in the capture phase, and stopPropagation() can't
        // suppress a same-phase listener on the same target) - e.g. Enter on
        // the shutdown confirm would invoke system_shutdown twice. Tab and
        // Space still need their browser defaults swallowed here, otherwise
        // Tab walks WebKit focus across the real <button> elements behind
        // the overlay and Enter/Space could activate them.
        if (state.view === 'settings') {
          if (e.code === 'Tab' || KB_PREVENT_DEFAULT.has(e.key)) e.preventDefault();
          return;
        }

        const ko = KB_KONAMI_ONLY[e.key];
        if (ko !== undefined) {
          if (advanceKonami(ko)) easterEggFound();
          return;
        }

        if (e.code === 'Tab') {
          e.preventDefault();
          e.stopPropagation();
          dispatch(e.shiftKey ? 'lb' : 'rb', 'kb');
          return;
        }

        const action = KB_TO_ACTION[e.key];
        if (action === undefined) return;

        if (KB_PREVENT_DEFAULT.has(e.key)) e.preventDefault();
        dispatch(action, 'kb');
      };
      window.addEventListener('keydown', handleKeyDown, { capture: true });
      register(() => window.removeEventListener('keydown', handleKeyDown, { capture: true }));

      // A touch or a click, only for the usage counters: what it does is up
      // to the element it lands on.
      const handlePointerDown = () => {
        if (!state.locked) inputSeen('pointer');
      };
      window.addEventListener('pointerdown', handlePointerDown, { capture: true });
      register(() =>
        window.removeEventListener('pointerdown', handlePointerDown, { capture: true }),
      );

      // Controller input
      const handleControllerInput = ({ payload }: { payload: ControllerInputPayload }) => {
        // Lock is the most-restrictive gate - when the launcher is
        // locked, swallow every controller event silently. We also skip
        // the lastInputAt bump so the locked window doesn't accidentally
        // count as activity for the idle timer (which is gated by lock
        // anyway, but symmetry helps).
        if (state.locked) return;

        // Bump activity timestamp BEFORE any gating, so even ignored controller
        // inputs reset the idle timer.
        setLastInputAt(performance.now());
        inputSeen('gamepad');

        // Idle overlay dismissal: any controller input dismisses it and is
        // then swallowed (acts like a screensaver wake-up press). The
        // cooldown timestamp is set here too so the next inputs are ignored.
        // We also navigate the carousel to whichever game was on screen.
        if (state.idleActive) {
          dismissIdleOverlay();
          return;
        }

        if (withinIdleDismissCooldown()) {
          return;
        }

        // Ignore inputs when this window isn't focused (e.g. user alt-tabbed, ingame menu is open)
        // Exception: while a game is running the launcher window has no OS focus,
        // but we still need the 'home' action to reach us so the in-game menu can be opened.
        if (import.meta.env.DEV) {
          log.debug(
            `[input] ${payload.action} hasFocus=${document.hasFocus()} gameRunning=${state.gameRunning} ingameMenuActive=${state.ingameMenuActive} closingGame=${closingGame()} closeConfirmActive=${closeConfirmActive()}`,
          );
        }

        if (!document.hasFocus() && !state.gameRunning) return;
        if (state.launching) return;
        if (closingGame()) return;

        // While a game is running but the launcher isn't focused (the game
        // window has OS focus), only `home` is allowed - it's the wake
        // signal that pauses the game and brings the launcher forward.
        // Everything else MUST be blocked here, even when stale frontend
        // flags (`ingameMenuActive`, `closeConfirmActive`, …) still claim
        // the launcher's menu is up. Otherwise controller events the user
        // is sending TO THE GAME also fire actions on a menu they can't
        // see, which is the bug being fixed.
        if (state.gameRunning && !document.hasFocus() && payload.action !== 'home') return;

        // While a game is running and the launcher IS focused, only 'home'
        // and the active modals are meaningful. The dispatcher handles
        // the modal cases internally; the in-game idle prompt is one of
        // those modals - when it's active we want every controller input
        // to reach the dispatcher.
        if (
          state.gameRunning &&
          payload.action !== 'home' &&
          !state.ingameMenuActive &&
          !closeConfirmActive() &&
          !inGameIdlePromptActive()
        )
          return;

        dispatch(payload.action, 'pad');
      };

      await registerStep('controller input listener', () =>
        listen<ControllerInputPayload>('controller_input', handleControllerInput),
      );

      await registerStep('controller-count listeners', () => useControllerCount({ actions }));

      await registerStep('game lifecycle listeners', () =>
        useGameLifecycle({
          state,
          actions,
          setGameStartedAt,
          setRestartable,
          setPlayingSubView,
          setCloseConfirmActive,
          setInGameIdlePromptActive,
          setIdleCountdownActive,
          setIdlePromptOpenedOverMenu,
          setClosingGame,
          endPlaytime,
          closedByIdle,
          setClosedByIdle,
          bumpLastInput: () => setLastInputAt(performance.now()),
          refetchPlaytimes,
          clearCloseTimeout,
          onLaunchFailed: launchFailed,
        }),
      );

      await registerStep('MQTT state listeners', () => useMqttStateListeners({ state, actions }));

      // Has the backend send again what happened before these were listening.
      invoke('page_ready').catch((err) => logError('page_ready failed', err));

      await registerStep('player', () =>
        usePlayer({
          state,
          actions,
          lastInputAt,
          bumpLastInput: () => setLastInputAt(performance.now()),
        }),
      );

      // Idle-mode timer: ticks every 2 s and decides whether to fire the
      // slideshow (no game running) or the in-game "still there?" prompt
      // (game running). Centralised in `useIdleController`; everything it
      // touches is exposed via the args below.
      await registerStep('idle timer', async () =>
        useIdleController({
          state,
          actions,
          lastInputAt,
          closeConfirmActive,
          closingGame,
          inGameIdlePromptActive,
          idleCountdownActive,
          gameStartedAt,
          setCloseConfirmActive,
          setIdleCountdownActive,
          setInGameIdleFocusIndex,
          setIdlePromptOpenedOverMenu,
          setInGameIdlePromptActive,
        }),
      );

      // The backend starts with the value from config.yaml.
      const vibration = localStorage.getItem('vibration');
      if (vibration !== null) {
        invoke('set_vibration_enabled', { enabled: vibration === '1' }).catch((err) =>
          logError('set_vibration_enabled failed', err),
        );
      }
    })();
  });

  const backgroundUrl = createMemo(() => currentGame()?.backgroundUrl ?? '');

  // Slideshow scope. Dismissing a slide selects the game it was showing,
  // so an unscoped screensaver is a way into a category the operator
  // locked away - see `slideshowGames`.
  const idleGames = createMemo(() => slideshowGames(state));

  function returnToGame() {
    log.debug('[returnToGame] called');
    actions.setIngameMenuActive(false);
    invoke('close_ingame_menu', { leaveGame: false })
      .then(() => log.debug('[returnToGame] close_ingame_menu resolved'))
      .catch((err) => logError('close_ingame_menu (returnToGame) failed', err));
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
    if (!closeGame) idlePromptAnswer = 'returned';
    const resume = closeGame ? false : !idlePromptOpenedOverMenu();
    invoke('resolve_ingame_idle_prompt', { closeGame, resume }).catch((err) =>
      logError('resolve_ingame_idle_prompt failed', err),
    );
    setIdlePromptOpenedOverMenu(false);
  }

  function clearCloseTimeout() {
    if (closeTimeout === null) return;
    clearTimeout(closeTimeout);
    closeTimeout = null;
  }

  /** Shows the closing screen until `game_stopped`, with `stop_game` as the way out. */
  function showClosing() {
    actions.setIngameMenuActive(false);
    setPlayingSubView(null);
    setClosingGame(true);
    // A timer left over from an earlier call would fire `stop_game` up to
    // 30 s later, by which time it could be killing the *next* game.
    clearCloseTimeout();
    closeTimeout = setTimeout(() => {
      closeTimeout = null;
      invoke('stop_game').catch((err) => logError('stop_game (force close) failed', err));
    }, FORCE_CLOSE_TIMEOUT_MS);
  }

  function doCloseGame() {
    showClosing();
    invoke('close_ingame_menu', { leaveGame: true }).catch((err) =>
      logError('close_ingame_menu (leave game) failed', err),
    );
  }

  /** Close the running game and start it again the way it was started. */
  function restartGame() {
    showClosing();
    invoke('restart_game').catch((err) => {
      logError('restart_game failed', err);
      // The game is still there, paused: back to its menu.
      clearCloseTimeout();
      setClosingGame(false);
      if (state.gameRunning) actions.setIngameMenuActive(true);
    });
  }

  /** Ask before closing or restarting the running game, with Cancel pre-selected. */
  function askToClose(kind: 'exit' | 'restart') {
    closeConfirmed = false;
    countUsage(kind === 'restart' ? 'restart_dialog' : 'exit_dialog', 'shown');
    setCloseConfirmKind(kind);
    setCloseConfirmFocusIndex(1);
    setCloseConfirmActive(true);
  }

  function confirmClose() {
    closeConfirmed = true;
    setCloseConfirmActive(false);
    if (closeConfirmKind() === 'restart') restartGame();
    else doCloseGame();
  }

  /**
   * Handle a selection from the consolidated in-game menu. Items: Resume
   * game, Restart game (a `restartable` launch option), Settings, Help, About game (each individually toggle-able via
   * config), Exit game. Launcher-wide concerns (Restart launcher, Restart
   * PC, Shutdown PC) are intentionally NOT exposed here - they live in the
   * main Settings menu instead.
   */
  function handlePlayingMenuItem(id: PlayingMenuItem['id']) {
    countUsage('ingame_menu', id);
    if (id === 'help') countGame('game_help', runningGame());
    switch (id) {
      case 'resume':
        setPlayingSubView(null);
        // `returnToGame` clears `ingameMenuActive` (the single source of
        // truth for "the in-game menu is up").
        returnToGame();
        break;
      case 'restart':
        askToClose('restart');
        break;
      case 'settings':
        // From the in-game menu, "Settings" should land directly on the
        // language/volume preferences pane - the user already paused a
        // game; surfacing the full main-menu list (with Help / About /
        // Restart / Shutdown) would be noisy. The SettingsMenu honours
        // the one-shot subview hint and treats the back action as
        // "close all the way out" when it was opened directly into a
        // subview, which is exactly the behaviour we want here.
        setSettingsInitialSubView('preferences');
        actions.setView('settings');
        // Keep the playing-menu state so we can return to it after settings
        // closes. SettingsMenu's close() resets view to 'main', which would
        // wipe the in-game state - but the lifecycle effect that promotes
        // gameRunning back to 'playing' will re-enter cleanly.
        break;
      case 'help':
        setPlayingSubView('help');
        break;
      case 'about':
        setPlayingSubView('about-game');
        break;
      case 'exit':
        askToClose('exit');
        break;
    }
  }

  /** Begin a launch, either immediately or via the pre-launch countdown. */
  function startLaunchOrCountdown(game: Game, optionIndex: number, slot: number | null = null) {
    if (state.uiConfig.launchDelaySecs > 0) {
      actions.setLaunchingGame(game, optionIndex, slot);
      invoke('notify_pre_launching', { gameId: game.id }).catch((err) =>
        logError('notify_pre_launching failed', err),
      );
    } else {
      actions.setLaunching(true);
      doLaunch(game.id, optionIndex, slot);
    }
  }

  function doLaunch(gameId: string, option: number, slot: number | null) {
    const game = state.games.find((g) => g.id === gameId) ?? null;
    gameViewed(game);
    countGame('game_launch', game);
    invoke('launch_game', { id: gameId, option, slot }).catch(launchFailed);
  }

  /** No game_started will come: leave the launching screen. */
  function launchFailed(err: LauncherError) {
    if (err?.kind === 'cancelled') log.info('the launch was called off');
    else logError('launching the game failed', err);
    actions.setLaunching(false);
    actions.setView('main');
    if (err?.kind === 'savesUnavailable') showPlayerNotice(actions, t('player.savesUnavailable'));
  }

  /** Label of the option a multi-option game is launching with, else null. */
  const launchingOptionLabel = createMemo(() => {
    const game = state.launchingGame;
    if (game && state.launchingSlot !== null) return personalSlotLabel(state.launchingSlot);
    if (!game || game.launchOptions.length < 2) return null;
    const option = game.launchOptions[state.launchingOptionIndex];
    return option ? launchOptionLabel(option, state.launchingOptionIndex) : null;
  });

  return (
    <div class="appRoot">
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
          !state.idleActive &&
          !state.locked
        }
      >
        <CenterPanel />
        <GameCarousel />
        <Show when={state.launchPickerOpen && currentGame()}>
          {(game) => (
            <LaunchOptionsPicker
              game={game()}
              tiles={actions.currentLaunchTiles()}
              selectedIndex={state.selectedLaunchOptionIndex}
              keepsProgress={state.player.info !== null && state.player.personalSaves}
              onLaunch={(index) => {
                const tile = actions.currentLaunchTiles()[index];
                if (tile)
                  activateLaunchTile({ state, actions, startLaunchOrCountdown }, game(), tile);
              }}
            />
          )}
        </Show>
        <Show when={state.view === 'account'}>
          <AccountPanel
            onSignOut={() => signOutPlayer(state, 'user')}
            onSignedIn={() => startSignInLaunch({ state, actions, startLaunchOrCountdown })}
            onGuest={() => startSignInLaunch({ state, actions, startLaunchOrCountdown })}
          />
        </Show>
        <PlayerBadge />
        <BottomBar />
        <Show when={state.uiConfig.notch?.image || state.uiConfig.notch?.text}>
          <TopNotch image={state.uiConfig.notch?.image} text={state.uiConfig.notch?.text} />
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
            optionLabel={launchingOptionLabel()}
            delaySecs={state.uiConfig.launchDelaySecs}
            onLaunch={() => {
              const id = game().id;
              const option = state.launchingOptionIndex;
              const slot = state.launchingSlot;
              actions.setLaunchingGame(null);
              actions.setLaunching(true);
              doLaunch(id, option, slot);
            }}
            onCancel={() => {
              countGame('launch_cancel', game());
              actions.setLaunchingGame(null);
              invoke('cancel_pre_launching').catch((err) =>
                logError('cancel_pre_launching failed', err),
              );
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
        when={state.gameRunning || state.launching || closingGame() || state.view === 'playing'}
      >
        <PlayingView
          phase={playingPhase()}
          game={runningGame() ?? state.launchingGame ?? currentGame() ?? null}
          totalPlaytimeSecs={totalPlaytimeSecs()}
          sessionPlaytimeSecs={sessionPlaytimeSecs()}
          menuActive={state.ingameMenuActive}
          selectedMenuIndex={playingMenuIndex()}
          subView={playingSubView()}
          helpHtml={perGameHelpHtml()}
          generalHelpHtml={generalHelpHtml()}
          menuVisibility={playingMenuVisibility()}
          onMenuItemClicked={handlePlayingMenuItem}
          onBackFromSubView={() => setPlayingSubView(null)}
        />
      </Show>

      {/* Exit / restart confirmation dialog (explicit) - sits over the playing view. */}
      <Show when={closeConfirmActive() && !closingGame()}>
        <ExitGameDialog
          gameTitle={runningGameTitle()}
          variant={closeConfirmKind()}
          focusIndex={closeConfirmFocusIndex()}
          cancelLabel={t('hints.cancel')}
          onClose={confirmClose}
          onCancel={() => setCloseConfirmActive(false)}
        />
      </Show>

      {/*
        In-game idle prompt - same dialog. The countdown is armed when the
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
           * resumes it accordingly - this just makes the button label
           * match what actually happens when the user picks it.
           */
          cancelLabel={
            idlePromptOpenedOverMenu() ? t('playing.returnToMenu') : t('idle.returnToGame')
          }
          /*
           * User-initiated Close Game ('a' on focusIndex=0). They gave
           * input, so we leave `closedByIdle` false and the post-game flow
           * treats this like any normal close - the slideshow won't slam
           * on, and the lastInputAt bump runs so a subsequent input doesn't
           * get swallowed by the slideshow's wake-up cooldown.
           */
          onClose={() => {
            setInGameIdlePromptActive(false);
            setIdleCountdownActive(false);
            doCloseGame();
          }}
          /*
           * Countdown reached zero with no input - the user genuinely
           * walked away. Latch `closedByIdle` so the unlistenStopped
           * handler skips the input-bump and arms the slideshow
           * immediately, exactly the behaviour the auto-close path is
           * designed for.
           */
          onAutoClose={() => {
            idlePromptAnswer = 'auto_closed';
            setInGameIdlePromptActive(false);
            setIdleCountdownActive(false);
            setClosedByIdle(true);
            doCloseGame();
            signOutPlayer(state, 'idle');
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
          games={idleGames()}
          categories={state.categories}
          slideDurationSecs={state.uiConfig.idleMode.slideDurationSecs}
          startDelaySecs={state.uiConfig.idleMode.startDelaySecs}
          bottomLabel={state.uiConfig.idleMode.bottomLabel}
          onSlideChange={(gameId, image) => {
            batch(() => {
              setIdleCurrentGameId(gameId);
              setIdleCurrentImage(image);
            });
          }}
          onDismiss={dismissIdleOverlay}
        />
      </Show>

      <Show when={state.locked}>
        <LockOverlay />
      </Show>

      <PlayerNotice />
    </div>
  );
}

export default function App() {
  return (
    <LauncherStoreProvider>
      <LauncherApp />
    </LauncherStoreProvider>
  );
}
