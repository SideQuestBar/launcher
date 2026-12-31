// SPDX-License-Identifier: GPL-3.0-or-later
/**
 * Game-session lifecycle: `game_started`, `game_stopped` and
 * `game_restart_failed` Tauri listeners.
 *
 * On `game_started` this hook just records the timestamp (used by the idle
 * prompt's post-launch grace), flips the store's `gameRunning` /
 * `launching` flags and closes whatever was open on the launcher.
 *
 * On `game_stopped` it tears down every piece of in-game UI state - the
 * close-game dialog, the in-game menu, the idle prompt, the close-timeout
 * fallback - and either re-arms the slideshow immediately (if the game
 * was auto-closed by the idle prompt) or bumps `lastInputAt` so the
 * screensaver doesn't pounce on the user's next keypress.
 *
 * A game closed to be started again (`restarting`) goes from the closing
 * screen to the launching one instead of back to the carousel.
 *
 * The cleanup invariants are spread across many signals so the hook
 * accepts them all as setters; that's intentional. Centralising the
 * clear-everything-on-stop behaviour here makes it easier to reason about
 * what state is actually session-scoped vs. launcher-scoped.
 */
import { listen } from '@tauri-apps/api/event';
import { log } from '../lib/log';
import { canShowSlideshow, type LauncherActions, type LauncherState } from '../store';
import type {
  GameRestartFailedPayload,
  GameStartedPayload,
  GameStoppedPayload,
  LauncherError,
  StartedOption,
} from '../types';

export interface UseGameLifecycleArgs {
  state: LauncherState;
  actions: LauncherActions;

  // ---- session-scoped signal setters cleared on stop ----
  /** Records the monotonic (`performance.now()`) launch instant. */
  setGameStartedAt: (t: number) => void;
  /** Whether the in-game menu offers to restart the running game. */
  setRestartable: (v: boolean) => void;
  /** The launch option the running game was started with. */
  setStartedOption: (v: StartedOption | null) => void;
  setCloseConfirmActive: (v: boolean) => void;
  setInGameIdlePromptActive: (v: boolean) => void;
  setIdleCountdownActive: (v: boolean) => void;
  setIdlePromptOpenedOverMenu: (v: boolean) => void;
  setClosingGame: (v: boolean) => void;

  /** Ends the live playtime of the session, or carries it over to the restarted game. */
  endPlaytime: (restarting: boolean) => void;

  // ---- accessors ----
  /** Whether the most recent close was triggered by the idle auto-close. */
  closedByIdle: () => boolean;
  /** Cleared when consumed; the hook flips it back to `false` on stop. */
  setClosedByIdle: (v: boolean) => void;

  // ---- callbacks ----
  /**
   * Wrapper around `setLastInputAt` - invoked when a user-driven game stop
   * fires so the idle timer is reset. The hook does NOT call this when
   * `closedByIdle` was true (that path arms the slideshow directly).
   */
  bumpLastInput: () => void;
  /**
   * Refresh the per-game playtime totals from the backend. Run after every
   * `game_stopped` so the carousel reflects the new total without a manual
   * reload.
   */
  refetchPlaytimes: () => void;
  /**
   * Drop the session-scoped close-timeout (set by `doCloseGame` as a 30 s
   * fallback in case the backend never reports an exit). The hook owns
   * clearing it because the timer is no longer needed once the game has
   * actually stopped.
   */
  clearCloseTimeout: () => void;
  /** The signed-in player's save of the game has something new in it. */
  onProgressSaved: (gameId: string) => void;
  /** Leave the launching screen: the game that was being restarted didn't start. */
  onLaunchFailed: (error: LauncherError) => void;
}

/**
 * Registers the listeners and returns a cleanup that unregisters them.
 */
export async function useGameLifecycle(args: UseGameLifecycleArgs): Promise<() => void> {
  const {
    state,
    actions,
    setGameStartedAt,
    setRestartable,
    setStartedOption,
    setCloseConfirmActive,
    setInGameIdlePromptActive,
    setIdleCountdownActive,
    setIdlePromptOpenedOverMenu,
    setClosingGame,
    endPlaytime,
    closedByIdle,
    setClosedByIdle,
    bumpLastInput,
    refetchPlaytimes,
    clearCloseTimeout,
    onProgressSaved,
    onLaunchFailed,
  } = args;

  const unlistenStarted = await listen<GameStartedPayload>('game_started', ({ payload }) => {
    actions.setLaunching(false);
    actions.setGameRunning(true, payload.gameId);
    // A game started over MQTT finds the launcher in any view, counting down
    // to another game or showing the slideshow. The in-game menu only takes
    // input in this view, and the other two would swallow the first press.
    actions.setView('playing');
    actions.setLaunchingGame(null);
    actions.setIdleActive(false);
    setRestartable(payload.restartable);
    setStartedOption(
      payload.launchOption ? { index: payload.option, option: payload.launchOption } : null,
    );
    // Start the post-launch grace clock - the in-game idle prompt is
    // suppressed until `postLaunchGraceSecs` have elapsed. Monotonic
    // (`performance.now()`), like every other elapsed-time measurement in
    // the launcher, so an NTP step can't skew the grace or the live
    // playtime readout.
    setGameStartedAt(performance.now());
  });

  const unlistenStopped = await listen<GameStoppedPayload>('game_stopped', ({ payload }) => {
    endPlaytime(payload.restarting);
    // Before anything else goes: without a game running, launching or closing
    // the carousel would show for a moment. The game's id stays, for its name
    // on the launching screen.
    if (payload.restarting) actions.setLaunching(true);
    actions.setGameRunning(false, payload.restarting ? payload.gameId : null);
    setRestartable(false);
    actions.setIngameMenuActive(false);
    setStartedOption(null);
    setCloseConfirmActive(false);
    setInGameIdlePromptActive(false);
    setIdleCountdownActive(false);
    setIdlePromptOpenedOverMenu(false);
    clearCloseTimeout();
    setClosingGame(false);
    // Reset the session clock so the live playtime memo doesn't carry
    // forward into a subsequent session before `game_started` re-arms it.
    setGameStartedAt(0);
    // Switch back to the main carousel so the user can pick the next one.
    if (state.view === 'playing' && !payload.restarting) actions.setView('main');

    const wasClosedByIdle = closedByIdle();
    setClosedByIdle(false);
    if (wasClosedByIdle) {
      // The game was just auto-closed by the idle prompt. Skip the input
      // bump (we want the slideshow back immediately) and arm it now -
      // the idle interval would otherwise wait another 2 s tick. The
      // eligibility rules are exactly the idle timer's, so they come from
      // the same helper (only_game / locked-category included).
      if (state.uiConfig.idleMode.idleTimeoutSecs > 0 && canShowSlideshow(state)) {
        actions.setIdleActive(true);
      }
    } else {
      // The user just returned from a game session - bump activity so
      // the idle screensaver doesn't immediately swallow their next
      // input.
      bumpLastInput();
    }
    refetchPlaytimes();
    if (payload.progressSaved && !payload.restarting) onProgressSaved(payload.gameId);
    if (payload.exitCode !== 0 && payload.exitCode !== null) {
      log.warn(`Game '${payload.gameId}' exited with code ${payload.exitCode}`);
    }
  });

  const unlistenRestartFailed = await listen<GameRestartFailedPayload>(
    'game_restart_failed',
    ({ payload }) => {
      endPlaytime(false);
      actions.setGameRunning(false);
      onLaunchFailed(payload.error);
    },
  );

  return () => {
    unlistenStarted();
    unlistenStopped();
    unlistenRestartFailed();
  };
}
