// SPDX-License-Identifier: GPL-3.0-or-later
/**
 * Idle-mode timer that drives both the kiosk slideshow and the in-game
 * "still there?" auto-close prompt.
 *
 * The hook itself is just a 2-second interval; the launcher state and the
 * decision-making both live in the caller. The interval ticks, gathers
 * the relevant signals via the supplied accessors, and either:
 *
 * 1. Fires the slideshow when no game is running and the launcher has
 *    been idle for `idleTimeoutSecs`. Auto-dismisses any stale modal /
 *    overlay first so the slideshow appears over a clean home screen.
 *
 * 2. Fires the in-game idle prompt when a game is running and idle. The
 *    prompt brings the launcher back to the foreground via the
 *    `trigger_ingame_idle_prompt` Tauri command and arms the auto-close
 *    countdown. Suppresses itself for `postLaunchGraceSecs` after the
 *    last `game_started` event so loading screens don't trip it.
 *
 * Returns the interval handle's cleanup so the caller can register it
 * with `onCleanup`.
 */
import { invoke } from '@tauri-apps/api/core';
import { logError } from '../lib/log';
import { canShowSlideshow, type LauncherActions, type LauncherState } from '../store';

export interface UseIdleControllerArgs {
  state: LauncherState;
  actions: LauncherActions;

  // ---- accessors ----
  lastInputAt: () => number;
  closeConfirmActive: () => boolean;
  closingGame: () => boolean;
  inGameIdlePromptActive: () => boolean;
  idleCountdownActive: () => boolean;
  gameStartedAt: () => number;

  // ---- setters ----
  setCloseConfirmActive: (v: boolean) => void;
  setIdleCountdownActive: (v: boolean) => void;
  setInGameIdleFocusIndex: (i: number) => void;
  setIdlePromptOpenedOverMenu: (v: boolean) => void;
  setInGameIdlePromptActive: (v: boolean) => void;

  /** Tick interval in milliseconds. Defaults to 2000. */
  intervalMs?: number;
}

const DEFAULT_TICK_MS = 2000;

/**
 * How long somebody may need for signing in on their phone, where no input
 * reaches the launcher: the platform's logins are valid for five minutes.
 */
const SIGN_IN_MS = 5 * 60_000;

/**
 * Starts the idle interval and returns a cleanup that clears it.
 */
export function useIdleController(args: UseIdleControllerArgs): () => void {
  const {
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
    intervalMs = DEFAULT_TICK_MS,
  } = args;

  /** The last tick that found the launcher locked: nobody could give input. */
  let lockedAt = 0;

  const id = window.setInterval(() => {
    const cfg = state.uiConfig.idleMode;
    if (cfg.idleTimeoutSecs <= 0) return;
    if (state.locked) {
      lockedAt = performance.now();
      return;
    }
    // Both setter and reader use `performance.now()` (monotonic) so an NTP
    // step backwards mid-session can't yield a negative delta.
    const idleMs = performance.now() - Math.max(lastInputAt(), lockedAt);
    if (idleMs <= cfg.idleTimeoutSecs * 1000) return;

    // Branch 1: in-game idle prompt.
    //
    // Note: the in-game menu being open does NOT suppress the idle
    // prompt - leaving the launcher idle on the menu is exactly the
    // case where the auto-close is most useful (someone walked away
    // from the cabinet mid-pause). The prompt simply layers on top of
    // the menu; if the user picks "Return to Game" while the menu was
    // already up, the resolution path keeps the game paused so they
    // come back to the menu instead of being thrown into the game.
    // An unanswered "Exit game?" or "Restart game?" makes way for it.
    if (state.gameRunning) {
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
      // `gameStartedAt` is monotonic (`performance.now()`) for the same
      // reason `lastInputAt` is: a wall-clock step would make the elapsed
      // grace negative and pin the prompt shut for the length of the step.
      if (startedAt > 0 && performance.now() - startedAt < graceMs) return;
      // Remember whether the menu was already up when the prompt fired
      // so the resolution path can decide whether to resume the game.
      setIdlePromptOpenedOverMenu(state.ingameMenuActive);
      setCloseConfirmActive(false);
      // Pre-select Return to Game (right) so the danger action is never
      // the default - user must explicitly nav_left to close.
      setInGameIdleFocusIndex(1);
      setIdleCountdownActive(true);
      setInGameIdlePromptActive(true);
      invoke('trigger_ingame_idle_prompt').catch((err) =>
        logError('trigger_ingame_idle_prompt failed', err),
      );
      return;
    }

    // Branch 2: slideshow. `canShowSlideshow` owns the only_game /
    // locked-category / no-eligible-games gates so this hook, the
    // post-game re-arm and the MQTT trigger can't drift apart.
    if (!canShowSlideshow(state)) return;
    if (state.idleActive) return;
    // The launching window (countdown finished, game not yet `started`)
    // is the brief "we're spawning the process" period - slideshow has
    // no business kicking in here, gameRunning is about to flip true.
    if (state.launching) return;
    // Stale flags from a finished session - defensive only; the
    // game_stopped listener clears all of these. If they're still set
    // when no game is running, the user can't recover via the carousel
    // anyway, so we treat them as nothing-to-see.
    if (closeConfirmActive()) return;
    if (closingGame()) return;
    // Media overlay: the user may be actively viewing media without
    // generating any controller input. Don't promote the launcher to the
    // slideshow over media the user is looking at - bumping `lastInputAt`
    // from inside the viewer can't distinguish "viewing" from "walked
    // away", so the pragmatic call is just to suppress idle while the
    // media overlay is mounted at all. The user dismisses with B / X and
    // then the carousel is the active view; the timer resumes from the
    // next input event.
    if (state.view === 'media') return;

    // Easter-egg overlay: the user is interacting via the right stick,
    // which gilrs deliberately doesn't surface as `controller_input` -
    // so `lastInputAt` would never advance and the idle timer would
    // dismiss them mid-rotation. Suppress idle entirely while the
    // overlay is up; the user dismisses with B explicitly.
    if (state.view === 'easter-egg') return;

    if (state.view === 'account' && !state.player.info && idleMs < SIGN_IN_MS) return;

    // Auto-dismiss anything sitting on top of the main carousel view so
    // the slideshow shows over a clean home screen. The user has been
    // idle for `idleTimeoutSecs` - whatever modal or alternate view
    // they left up, they're not coming back to it imminently.
    if (state.launchingGame !== null) {
      // Pre-launch countdown: cancel back to the carousel before idling.
      actions.setLaunchingGame(null);
      invoke('cancel_pre_launching').catch((err) =>
        logError('cancel_pre_launching (idle) failed', err),
      );
    }
    if (state.view === 'settings' || state.view === 'account') {
      actions.setView('main');
    }

    actions.setIdleActive(true);
  }, intervalMs);

  return () => window.clearInterval(id);
}
