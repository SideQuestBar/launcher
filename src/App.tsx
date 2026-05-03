import './App.css';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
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
import ClosingGameOverlay from './components/ClosingGameOverlay';
import EasterEggOverlay from './components/EasterEggOverlay';
import GameCarousel from './components/GameCarousel';
import GameRunningOverlay from './components/GameRunningOverlay';
import IdleOverlay from './components/IdleOverlay';
import IngameMenu from './components/IngameMenu';
import LaunchCountdown from './components/LaunchCountdown';
import LoadingScreen from './components/LoadingScreen';
import LockOverlay from './components/LockOverlay';
import MediaOverlay from './components/MediaOverlay';
import SettingsMenu from './components/SettingsMenu';
import TopNotch from './components/TopNotch';
import { t } from './i18n';
import { dispatchMediaInput } from './mediaEvents';
import { dispatchPanelInput } from './panelEvents';
import { dispatchSettingsInput } from './settingsEvents';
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
  let closeTimeout: ReturnType<typeof setTimeout> | null = null;

  const filteredGames = createMemo(() => {
    if (state.onlyGameId !== null)
      return state.games.filter((g) => g.id === state.onlyGameId);
    return state.games.filter((g) => g.categoryId === state.selectedCategoryId);
  });

  const currentGame = createMemo(
    () => filteredGames()[state.selectedGameIndex],
  );

  const runningGameTitle = createMemo(
    () =>
      state.games.find((g) => g.id === state.runningGameId)?.title ??
      t('game.fallbackTitle'),
  );

  // Notify backend of selected game changes for MQTT state reporting
  createEffect(() => {
    const game = currentGame();
    invoke('notify_selected_game', { gameId: game?.id ?? null }).catch((err) =>
      console.error('notify_selected_game failed:', err),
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
      // Any input dismisses it and is otherwise swallowed.
      if (state.idleActive) {
        actions.setIdleActive(false);
        setLastInputAt(Date.now());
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

      // When the ingame overlay is active (launcher focused, game paused)
      // only A (return), B (open close confirm), and home (return) are handled.
      if (state.ingameMenuActive) {
        switch (action) {
          case 'a':
            returnToGame();
            break;
          case 'b':
            setCloseConfirmFocusIndex(1);
            setCloseConfirmActive(true);
            break;
          case 'home':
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
          if (state.view === 'main') actions.setView('settings');
          else if (state.view === 'settings') actions.setView('main');
          else if (state.view === 'media') actions.setView('main');
          break;
        case 'home':
          // Pause + window raise is handled by Rust (controller.rs) before this
          // event is emitted, so we only need to update frontend state here.
          // Only meaningful from the controller — keyboard never produces 'home'.
          if (state.gameRunning && !state.ingameMenuActive && !closingGame()) {
            actions.setIngameMenuActive(true);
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
      // the launcher reliably regardless of what view we left it on.
      if (state.idleActive) {
        actions.setIdleActive(false);
        return;
      }

      // Any key dismisses the easter-egg overlay (matches legacy behaviour:
      // this gate sat above all other guards in the original handler).
      if (state.view === 'easter-egg') {
        actions.setView('main');
        return;
      }

      if (state.locked) return;
      if (state.gameRunning) return;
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
        // then swallowed (acts like a screensaver wake-up press).
        if (state.idleActive) {
          actions.setIdleActive(false);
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
        if (
          state.gameRunning &&
          payload.action !== 'home' &&
          !state.ingameMenuActive &&
          !closeConfirmActive()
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
      },
    );

    const unlistenStopped = await listen<GameStoppedPayload>(
      'game_stopped',
      ({ payload }) => {
        actions.setGameRunning(false);
        actions.setIngameMenuActive(false);
        setCloseConfirmActive(false);
        if (closeTimeout !== null) {
          clearTimeout(closeTimeout);
          closeTimeout = null;
        }
        setClosingGame(false);
        // The user just returned from a game session — bump activity so the
        // idle screensaver doesn't immediately swallow their next input,
        // and refresh the persisted playtime totals.
        setLastInputAt(Date.now());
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

    // Idle-mode timer: ticks every 2s and toggles `idleActive` when the
    // launcher has been quiet for `timeoutSecs` AND we're on the main view
    // with nothing modal in flight. The dispatcher / input handlers reset
    // `lastInputAt` on every input.
    const idleInterval = window.setInterval(() => {
      const cfg = state.uiConfig.idleMode;
      if (!cfg.enabled || cfg.playlist.length === 0) return;
      if (state.idleActive) return;
      if (state.view !== 'main') return;
      if (state.gameRunning) return;
      if (state.locked) return;
      if (state.launching) return;
      if (state.launchingGame !== null) return;
      if (state.ingameMenuActive) return;
      if (closeConfirmActive()) return;
      if (closingGame()) return;
      if (Date.now() - lastInputAt() > cfg.timeoutSecs * 1000) {
        actions.setIdleActive(true);
      }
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

  function doCloseGame() {
    actions.setIngameMenuActive(false);
    setClosingGame(true);
    closeTimeout = setTimeout(() => {
      invoke('stop_game').catch(console.error);
    }, 30_000);
    invoke('close_ingame_menu', { leaveGame: true }).catch(console.error);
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

      <Show when={state.view !== 'loading'}>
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

      <Show when={state.gameRunning && !closingGame()}>
        <GameRunningOverlay
          gameTitle={runningGameTitle()}
          ingameMenuActive={state.ingameMenuActive}
        />
      </Show>

      <Show when={closeConfirmActive()}>
        <IngameMenu
          gameTitle={runningGameTitle()}
          focusIndex={closeConfirmFocusIndex()}
          onClose={doCloseGame}
          onCancel={() => setCloseConfirmActive(false)}
        />
      </Show>

      <Show when={closingGame()}>
        <ClosingGameOverlay gameTitle={runningGameTitle()} />
      </Show>

      <Show when={state.view === 'easter-egg'}>
        <EasterEggOverlay />
      </Show>

      <Show when={state.idleActive}>
        <IdleOverlay
          playlist={state.uiConfig.idleMode.playlist}
          onDismiss={() => {
            actions.setIdleActive(false);
            setLastInputAt(Date.now());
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
