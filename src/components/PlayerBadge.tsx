// SPDX-License-Identifier: GPL-3.0-or-later
import { Show } from 'solid-js';
import { useLauncherStore } from '../store';
import PlayerAvatar from './PlayerAvatar';
import s from './PlayerBadge.module.css';

/** Who is signed in, in the top-right corner of the carousel. */
export default function PlayerBadge() {
  const [state] = useLauncherStore();
  return (
    <Show when={state.player.info}>
      {(player) => (
        <div class={s.badge} data-testid="player-badge">
          <PlayerAvatar player={player()} />
          <span class={s.name}>{player().name}</span>
        </div>
      )}
    </Show>
  );
}
