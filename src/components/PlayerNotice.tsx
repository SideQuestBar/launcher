// SPDX-License-Identifier: GPL-3.0-or-later
import { Show } from 'solid-js';
import { useLauncherStore } from '../store';
import s from './PlayerNotice.module.css';

/** A short message about the player (signed out, a favourite that failed, …). */
export default function PlayerNotice() {
  const [state] = useLauncherStore();
  return (
    <Show when={state.player.notice}>
      {(text) => (
        <div class={s.notice} role="status">
          {text()}
        </div>
      )}
    </Show>
  );
}
