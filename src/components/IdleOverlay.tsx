import { createMemo, createSignal, onCleanup, Show } from 'solid-js';
// `@videojs/html` v10 registers its custom elements as side effects.
// We use the `background` preset — UI-less, designed for kiosk/screensaver
// playback. CSS sets `<background-video-skin>` to fill its parent.
import '@videojs/html/background';
import '@videojs/html/background/skin.css';
import {
  type ClassifiedMedia,
  classifyMedia,
  YT_ORIGIN,
  youtubeEmbedUrl,
} from '../lib/media';
import s from './IdleOverlay.module.css';

interface Props {
  playlist: string[];
  onDismiss: () => void;
}

// The idle playlist only ever resolves to youtube or video — image URLs are
// treated as videos (with a default mp4 mime) and will fail to play, but we
// don't otherwise filter them so misconfiguration is at least visible.
type IdleItem = Exclude<ClassifiedMedia, { kind: 'image' }>;

function asIdleItem(c: ClassifiedMedia): IdleItem {
  if (c.kind === 'image')
    return { kind: 'video', url: c.url, mime: 'video/mp4' };
  return c;
}

export default function IdleOverlay(props: Props) {
  const [index, setIndex] = createSignal(0);
  let videoRef: HTMLVideoElement | undefined;
  let iframeRef: HTMLIFrameElement | undefined;

  const safeIndex = createMemo(() => {
    const n = props.playlist.length;
    if (n === 0) return 0;
    const i = index();
    return ((i % n) + n) % n;
  });

  const currentItem = createMemo<IdleItem | null>(() => {
    const url = props.playlist[safeIndex()];
    return url ? asIdleItem(classifyMedia(url)) : null;
  });

  function advance() {
    setIndex((i) => i + 1);
  }

  function attachVideoEnded() {
    if (!videoRef) return;
    const handler = () => advance();
    videoRef.addEventListener('ended', handler);
    videoRef.addEventListener('error', handler);
    onCleanup(() => {
      videoRef?.removeEventListener('ended', handler);
      videoRef?.removeEventListener('error', handler);
    });
  }

  // YouTube postMessage handshake: tell the iframe we want to listen, then
  // forward `playerState === 0` (ended) to advance(). We avoid loading the
  // ~100KB youtube.com/iframe_api SDK by speaking the protocol directly.
  function attachYoutubeListener() {
    if (!iframeRef?.contentWindow) return;
    const win = iframeRef.contentWindow;
    const handshake = () => {
      win.postMessage(
        JSON.stringify({ event: 'listening', id: 1, channel: 'widget' }),
        YT_ORIGIN,
      );
    };
    iframeRef.addEventListener('load', handshake, { once: true });
    setTimeout(handshake, 500);

    const onMessage = (e: MessageEvent) => {
      if (e.source !== win || e.origin !== YT_ORIGIN) return;
      let data: unknown;
      try {
        data = typeof e.data === 'string' ? JSON.parse(e.data) : e.data;
      } catch {
        return;
      }
      const msg = data as
        | { event?: string; info?: { playerState?: number } }
        | undefined;
      if (msg?.event === 'infoDelivery' && msg.info?.playerState === 0) {
        advance();
      }
    };
    window.addEventListener('message', onMessage);
    onCleanup(() => window.removeEventListener('message', onMessage));
  }

  return (
    <button
      type="button"
      class={s.overlay}
      aria-label="Dismiss idle screensaver"
      onClick={() => props.onDismiss()}
      onKeyDown={() => props.onDismiss()}
    >
      <Show when={currentItem()}>
        {(item) => (
          <Show
            when={item().kind === 'youtube'}
            fallback={
              <background-video-player class={s.player}>
                <background-video-skin>
                  <background-video
                    ref={(el: HTMLVideoElement) => {
                      videoRef = el;
                      attachVideoEnded();
                    }}
                    src={(item() as { kind: 'video'; url: string }).url}
                    type={(item() as { kind: 'video'; mime: string }).mime}
                    autoplay
                    muted
                    playsinline
                    preload="auto"
                  />
                </background-video-skin>
              </background-video-player>
            }
          >
            <iframe
              ref={(el) => {
                iframeRef = el;
                attachYoutubeListener();
              }}
              class={s.iframe}
              src={youtubeEmbedUrl(
                (item() as { kind: 'youtube'; id: string }).id,
                {
                  jsapi: true,
                },
              )}
              allow="autoplay; fullscreen; encrypted-media"
              title="Idle screensaver"
            />
          </Show>
        )}
      </Show>
    </button>
  );
}
