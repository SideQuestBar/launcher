// SPDX-License-Identifier: GPL-3.0-or-later
import type { LauncherState } from '../store';

/** The slide on screen while the idle slideshow runs. */
export interface ShownSlide {
  gameId: string | null;
  image: string | null;
}

/**
 * What is on screen, in one line for the report of a crashed page
 * (`webview_report.rs`): the last ones before a crash tell whether it is tied
 * to a view, a game or a picture. For developers, so not translated, and it
 * never names the signed-in player. `webview_watchdog.rs` relies on the
 * `slideshow:` at the start.
 */
export function describeActivity(
  state: LauncherState,
  currentGameId: string | undefined,
  slide: ShownSlide,
): string {
  const parts: string[] = [];
  if (state.idleActive) {
    const file = slide.image?.split('?')[0].split('/').pop();
    parts.push(`slideshow: ${slide.gameId ?? 'no game'}${file ? ` (${file})` : ''}`);
  } else {
    parts.push(`${state.view}: ${currentGameId ?? 'no game'}`);
    if (state.selectedCategoryId) parts.push(`category ${state.selectedCategoryId}`);
  }
  if (state.view === 'media') parts.push(`screenshot ${state.selectedScreenshotIndex + 1}`);
  if (state.launchPickerOpen) parts.push('launch options open');
  if (state.launchingGame) parts.push(`countdown for ${state.launchingGame.id}`);
  if (state.launching) parts.push('launching');
  if (state.gameRunning) parts.push(`running ${state.runningGameId ?? 'a game'}`);
  if (state.ingameMenuActive) parts.push('in-game menu open');
  if (state.locked) parts.push('locked');
  if (state.player.info) parts.push('player signed in');
  return parts.join(', ');
}
