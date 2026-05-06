/**
 * Custom-event bridge between App.tsx's input dispatcher and the in-game
 * Help / About-game sub-view. Mirrors the pattern in `panelEvents.ts` (used
 * by the carousel info panel): the dispatcher fires a `playing_subview_input`
 * CustomEvent on `window`; the SubView component subscribes inside an
 * onMount + onCleanup so listener lifetimes track the component's lifetime.
 *
 * Using a window event instead of threading a ref or a store signal keeps
 * App.tsx unaware of any DOM details — it just emits "scroll up / scroll
 * down" and the subview decides which container to scroll.
 */
export type PlayingSubViewAction = 'scroll_up' | 'scroll_down';

export function dispatchPlayingSubViewInput(action: PlayingSubViewAction) {
  window.dispatchEvent(
    new CustomEvent<{ action: PlayingSubViewAction }>(
      'playing_subview_input',
      { detail: { action } },
    ),
  );
}
