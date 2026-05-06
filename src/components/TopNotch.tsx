// SPDX-License-Identifier: GPL-3.0-or-later
import { Show } from 'solid-js';
import styles from './TopNotch.module.css';

interface Props {
  image?: string | null;
  text?: string | null;
}

export default function TopNotch(props: Props) {
  return (
    <div class={styles.notch}>
      <Show when={props.image}>
        {(src) => (
          <img class={styles.image} src={src()} alt="" aria-hidden="true" />
        )}
      </Show>
      <Show when={props.text}>
        {(label) => <span class={styles.text}>{label()}</span>}
      </Show>
    </div>
  );
}
