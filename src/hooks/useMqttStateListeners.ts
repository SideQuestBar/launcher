// SPDX-License-Identifier: GPL-3.0-or-later
/**
 * Tauri listeners that mirror MQTT-driven state changes back into the
 * launcher store.
 *
 * The Rust MQTT thread emits `lock_changed`, `only_game_changed`,
 * `locked_category_changed`, `easter_egg_triggered`, and
 * `slideshow_triggered` whenever a remote command flips one of those
 * flags; this hook forwards each into the matching store action AND,
 * for `lock_changed`, fires the `apply_lock` Tauri command so the backend
 * can pause the running game and bring the launcher to the foreground
 * (or release both on unlock).
 *
 * The `only_game_changed`
 * branch additionally pins the carousel to index 0 because the previous
 * selection no longer makes sense once the carousel has been narrowed.
 *
 * Caller awaits the returned `Promise<() => void>` inside `onMount` and
 * registers the cleanup with `onCleanup`.
 */
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { logError } from '../lib/log';
import { canShowSlideshow, type LauncherActions, type LauncherState } from '../store';
import type {
  LockChangedPayload,
  LockedCategoryChangedPayload,
  OnlyGameChangedPayload,
} from '../types';

export interface UseMqttStateListenersArgs {
  state: LauncherState;
  actions: LauncherActions;
}

export async function useMqttStateListeners(args: UseMqttStateListenersArgs): Promise<() => void> {
  const { state, actions } = args;
  const playing = () => state.gameRunning || state.launching || state.launchingGame !== null;

  const unlistenLock = await listen<LockChangedPayload>('lock_changed', ({ payload }) => {
    actions.setLocked(payload.locked);
    // Pause / resume the running game and bring the launcher to the
    // foreground on the backend side. No-op when no game is running -
    // the `apply_lock` command exits early in that case.
    invoke('apply_lock', { locked: payload.locked }).catch((err) =>
      logError('apply_lock failed', err),
    );
    // A countdown would go on underneath the lock screen and start its game.
    if (payload.locked && state.launchingGame !== null) {
      actions.setLaunchingGame(null);
      invoke('cancel_pre_launching').catch((err) => logError('cancel_pre_launching failed', err));
    }
  });

  const unlistenOnlyGame = await listen<OnlyGameChangedPayload>(
    'only_game_changed',
    ({ payload }) => {
      actions.setOnlyGameId(payload.onlyGameId);
      if (payload.onlyGameId !== null) actions.setSelectedGameIndex(0);
    },
  );

  const unlistenLockedCategory = await listen<LockedCategoryChangedPayload>(
    'locked_category_changed',
    ({ payload }) => {
      actions.setLockedCategoryId(payload.lockedCategoryId);
    },
  );

  const unlistenEasterEgg = await listen('easter_egg_triggered', () => {
    // Over a game it would only keep Guide from opening the in-game menu.
    if (state.locked || playing()) return;
    actions.setView('easter-egg');
  });

  const unlistenSlideshow = await listen('slideshow_triggered', () => {
    // Same disable conditions the idle-timer tick applies (shared helper:
    // lock, only_game, locked-category, nothing eligible to show), plus
    // the ones specific to a manual trigger: don't start the slideshow
    // while a game is launching/running or when it's already up.
    if (!canShowSlideshow(state)) return;
    if (state.idleActive) return;
    if (playing()) return;
    // Dismiss any modal sitting on top of the carousel so the slideshow
    // shows over a clean main view.
    if (state.view !== 'main') actions.setView('main');
    actions.setIdleActive(true);
  });

  return () => {
    unlistenLock();
    unlistenOnlyGame();
    unlistenLockedCategory();
    unlistenEasterEgg();
    unlistenSlideshow();
  };
}
