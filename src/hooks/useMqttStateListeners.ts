// SPDX-License-Identifier: GPL-3.0-or-later
/**
 * Tauri listeners that mirror MQTT-driven state changes back into the
 * launcher store.
 *
 * The Rust MQTT thread emits `lock_changed` and `only_game_changed`
 * whenever a remote command flips one of those flags; this hook forwards
 * each into the matching store action AND, for `lock_changed`, fires the
 * `apply_lock` Tauri command so the backend can pause the running game
 * and bring the launcher to the foreground (or release both on unlock).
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
import type { LauncherActions } from '../store';
import type {
  LockChangedPayload,
  LockedCategoryChangedPayload,
  OnlyGameChangedPayload,
} from '../types';

export interface UseMqttStateListenersArgs {
  actions: LauncherActions;
}

export async function useMqttStateListeners(args: UseMqttStateListenersArgs): Promise<() => void> {
  const { actions } = args;

  const unlistenLock = await listen<LockChangedPayload>('lock_changed', ({ payload }) => {
    actions.setLocked(payload.locked);
    // Pause / resume the running game and bring the launcher to the
    // foreground on the backend side. No-op when no game is running —
    // the `apply_lock` command exits early in that case.
    invoke('apply_lock', { locked: payload.locked }).catch((err) =>
      console.error('apply_lock failed:', err),
    );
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

  return () => {
    unlistenLock();
    unlistenOnlyGame();
    unlistenLockedCategory();
  };
}
