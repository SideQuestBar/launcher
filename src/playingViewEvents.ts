// SPDX-License-Identifier: GPL-3.0-or-later
/**
 * Thin compatibility shim — see `src/lib/eventBus.ts` for the actual impl.
 *
 * The PlayingView's Help / About-game sub-view subscribes to the
 * `playing_subview_input` channel inside `onMount` so the dispatcher in
 * App.tsx stays oblivious to which DOM element is being scrolled.
 */
import { dispatch, type PlayingSubViewAction } from './lib/eventBus';

export type { PlayingSubViewAction };

export function dispatchPlayingSubViewInput(
  action: PlayingSubViewAction,
): void {
  dispatch('playing_subview_input', action);
}
