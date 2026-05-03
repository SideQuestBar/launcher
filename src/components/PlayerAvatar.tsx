// SPDX-License-Identifier: GPL-3.0-or-later
import { createSignal, Show } from 'solid-js';
import { playerInitials } from '../lib/player';
import type { PlayerInfo } from '../types';
import s from './PlayerAvatar.module.css';

/** The player's avatar, or their initials when there is none (or it fails to load). */
export default function PlayerAvatar(props: { player: PlayerInfo; size?: 'small' | 'large' }) {
  const [failed, setFailed] = createSignal(false);
  return (
    <span class={s.avatar} classList={{ [s.large]: props.size === 'large' }} aria-hidden="true">
      <Show when={props.player.image && !failed()} fallback={playerInitials(props.player.name)}>
        <img src={props.player.image ?? undefined} alt="" onError={() => setFailed(true)} />
      </Show>
    </span>
  );
}
