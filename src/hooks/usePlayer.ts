// SPDX-License-Identifier: GPL-3.0-or-later
/**
 * The signed-in player: loads the initial state, follows `player_changed`
 * (sign-in, sign-out - also the ones the platform decided, like ending the
 * session from the website - and favourites), and runs the inactivity sign-out
 * timer. Everything is inert when the backend has player sign-in disabled.
 */
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { t, tDynamic } from '../i18n';
import { logError } from '../lib/log';
import { shouldSignOutForIdle, signOutNoticeKey } from '../lib/player';
import { countUsage } from '../lib/usage';
import type { LauncherActions, LauncherState } from '../store';
import type { PlayerChangedPayload, PlayerSnapshot } from '../types';

const IDLE_TICK_MS = 5000;
const NOTICE_MS = 5000;

let noticeTimer: ReturnType<typeof setTimeout> | undefined;

/** Shows a short message about the player for a few seconds. */
export function showPlayerNotice(actions: LauncherActions, text: string) {
  if (noticeTimer !== undefined) clearTimeout(noticeTimer);
  actions.setPlayer({ notice: text });
  noticeTimer = setTimeout(() => {
    noticeTimer = undefined;
    actions.setPlayer({ notice: null });
  }, NOTICE_MS);
}

/** `user` when the player chose to, `idle` for inactivity. */
export function signOutPlayer(state: LauncherState, reason: 'user' | 'idle') {
  if (!state.player.info) return;
  countUsage('signout', reason);
  invoke('player_sign_out', { reason }).catch((err) => logError('player_sign_out failed', err));
}

/** The new list comes with `player_changed`, the answer may be too late for its player. */
export async function toggleFavorite(
  state: LauncherState,
  actions: LauncherActions,
  gameId: string,
) {
  const player = state.player.info?.id;
  countUsage('favorite', state.player.favorites.includes(gameId) ? 'removed' : 'added');
  try {
    await invoke('player_toggle_favorite', { gameId });
  } catch (err) {
    logError('player_toggle_favorite failed', err);
    if (state.player.info?.id === player) showPlayerNotice(actions, t('player.favoriteFailed'));
  }
}

export interface UsePlayerArgs {
  state: LauncherState;
  actions: LauncherActions;
  lastInputAt: () => number;
  /** Restarts the inactivity clock (a sign-in happens on the phone). */
  bumpLastInput: () => void;
  intervalMs?: number;
}

export async function usePlayer(args: UsePlayerArgs): Promise<() => void> {
  const { state, actions, lastInputAt, bumpLastInput, intervalMs = IDLE_TICK_MS } = args;
  const unlisten = await listen<PlayerChangedPayload>('player_changed', ({ payload }) => {
    if (payload.player && payload.player.id !== state.player.info?.id) bumpLastInput();
    actions.setPlayer({
      info: payload.player,
      favorites: payload.favorites,
      saves: payload.saves,
      stats: payload.stats ?? null,
      previews: payload.previews ?? [],
    });
    if (payload.reason) {
      showPlayerNotice(actions, tDynamic(signOutNoticeKey(payload.reason)) ?? '');
    }
  });
  try {
    const snap = await invoke<PlayerSnapshot>('get_player_state');
    actions.setPlayer({
      enabled: snap.enabled,
      idleSignOutSecs: snap.idleSignOutSecs,
      personalSaves: snap.personalSaves,
      info: snap.player,
      favorites: snap.favorites,
      saves: snap.saves,
      stats: snap.stats ?? null,
      previews: snap.previews ?? [],
    });
  } catch (err) {
    logError('get_player_state failed', err);
  }
  const timer = setInterval(() => {
    const idle = shouldSignOutForIdle({
      signedIn: state.player.info !== null,
      gameRunning: state.gameRunning,
      launching: state.launching || state.launchingGame !== null,
      idleSignOutSecs: state.player.idleSignOutSecs,
      idleMs: performance.now() - lastInputAt(),
    });
    if (idle) signOutPlayer(state, 'idle');
  }, intervalMs);
  return () => {
    unlisten();
    clearInterval(timer);
  };
}
