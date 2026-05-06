// SPDX-License-Identifier: GPL-3.0-or-later
/**
 * Tauri listeners that mirror MQTT-driven state changes back into the
 * launcher store.
 *
 * The Rust MQTT thread emits `lock_changed` and `only_game_changed`
 * whenever a remote command flips one of those flags; this hook just
 * forwards each into the matching store action. The `only_game_changed`
 * branch additionally pins the carousel to index 0 because the previous
 * selection no longer makes sense once the carousel has been narrowed.
 *
 * Caller awaits the returned `Promise<() => void>` inside `onMount` and
 * registers the cleanup with `onCleanup`.
 */
import { listen } from '@tauri-apps/api/event';
import type { LauncherActions } from '../store';
import type { LockChangedPayload, OnlyGameChangedPayload } from '../types';

export interface UseMqttStateListenersArgs {
  actions: LauncherActions;
}

export async function useMqttStateListeners(
  args: UseMqttStateListenersArgs,
): Promise<() => void> {
  const { actions } = args;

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

  return () => {
    unlistenLock();
    unlistenOnlyGame();
  };
}
