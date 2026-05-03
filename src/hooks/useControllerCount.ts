// SPDX-License-Identifier: GPL-3.0-or-later
/**
 * Wires the gamepad-connection Tauri events into the launcher store.
 *
 * The Rust controller thread emits `controller_connected` and
 * `controller_disconnected` whenever the kernel's `/dev/input` set changes;
 * this hook forwards each into a `+1` / `-1` adjustment on the store, then
 * fetches the initial count so we don't miss any events that fired before
 * the listeners were ready.
 *
 * Caller is responsible for awaiting the returned `Promise<() => void>`
 * inside `onMount` and registering the cleanup with `onCleanup`.
 */
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { logError } from '../lib/log';
import type { LauncherActions } from '../store';
import type { ControllerConnectionPayload } from '../types';

export interface UseControllerCountArgs {
  /** Store actions - needs `adjustControllerCount` and `setControllerCount`. */
  actions: LauncherActions;
}

/**
 * Registers the listeners and primes the count. Returns a single combined
 * cleanup that unregisters both listeners.
 */
export async function useControllerCount(args: UseControllerCountArgs): Promise<() => void> {
  const { actions } = args;

  const unlistenConnected = await listen<ControllerConnectionPayload>('controller_connected', () =>
    actions.adjustControllerCount(1),
  );

  const unlistenDisconnected = await listen<ControllerConnectionPayload>(
    'controller_disconnected',
    () => actions.adjustControllerCount(-1),
  );

  // Fetch the count after registering listeners so we don't miss events
  // that fired before the listeners were ready.
  invoke<number>('get_controller_count')
    .then((n) => actions.setControllerCount(n))
    .catch((err) => logError('get_controller_count failed', err));

  return () => {
    unlistenConnected();
    unlistenDisconnected();
  };
}
