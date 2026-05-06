// SPDX-License-Identifier: GPL-3.0-or-later
import s from './EasterEggOverlay.module.css';

const VIDEO_ID = 'V_Nr31Lv6H8';

export default function EasterEggOverlay() {
  return (
    <div class={s.overlay}>
      <iframe
        src={`https://www.youtube.com/embed/${VIDEO_ID}?autoplay=1&rel=0`}
        class={s.iframe}
        allow="autoplay; fullscreen"
        title="???"
      />
    </div>
  );
}
