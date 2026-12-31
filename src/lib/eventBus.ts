// SPDX-License-Identifier: GPL-3.0-or-later
/**
 * Tiny typed wrapper around `window.dispatchEvent(new CustomEvent(...))`.
 *
 * The carousel info panel, the leaderboard and the in-game menu need a
 * fire-and-forget channel from `App.tsx`'s input dispatcher to a component
 * that owns its own DOM scroll container or tabs.
 * Using a window-level CustomEvent keeps the dispatcher unaware of any
 * DOM details - components subscribe inside `onMount` and tear down
 * inside `onCleanup`.
 *
 * The `settings` menu uses a different pattern (single-active-handler in
 * `settingsEvents.ts`) because it needs to be the exclusive consumer when
 * mounted; that one stays put.
 */

export type PanelAction = 'scroll_up' | 'scroll_down';
/** The in-game menu's content: scrolling it, and its previous / next tab. */
export type PlayingScrollAction = 'up' | 'down';
export type PlayingTabAction = 'prev' | 'next';
/** The leaderboard's previous / next period: right stick press, or LB / RB in the picker. */
export type LeaderboardAction = 'prev' | 'next';

/**
 * Map of every event name we dispatch to its `detail.action` payload type.
 * Add a new channel by adding a new key here - the `dispatch` and
 * `subscribe` overloads both pick up the new name automatically.
 */
export interface EventMap {
  panel_input: PanelAction;
  playing_scroll: PlayingScrollAction;
  playing_tab: PlayingTabAction;
  leaderboard_input: LeaderboardAction;
}

/**
 * Fire one event of the given name. The detail is wrapped in
 * `{ action }` to match every existing consumer's `event.detail.action`
 * unwrap pattern.
 */
export function dispatch<K extends keyof EventMap>(name: K, action: EventMap[K]): void {
  window.dispatchEvent(new CustomEvent<{ action: EventMap[K] }>(name, { detail: { action } }));
}

/**
 * Subscribe to an event channel. Returns an unsubscribe function callers
 * pass to `onCleanup`. Components MUST register inside `onMount` so the
 * SolidJS reactive owner is captured for the matching `onCleanup`.
 */
export function subscribe<K extends keyof EventMap>(
  name: K,
  handler: (action: EventMap[K]) => void,
): () => void {
  const wrapper = (e: Event) => {
    const detail = (e as CustomEvent<{ action: EventMap[K] }>).detail;
    handler(detail.action);
  };
  window.addEventListener(name, wrapper);
  return () => window.removeEventListener(name, wrapper);
}
