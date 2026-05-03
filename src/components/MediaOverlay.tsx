import { ChevronLeft, ChevronRight, Play } from 'lucide-solid';
import { createMemo, For, onCleanup, onMount, Show } from 'solid-js';
// `@videojs/html` v10 — UI-less `background` preset for screenshot-area videos.
// Side-effect import registers the custom elements; CSS sets layout.
import '@videojs/html/background';
import '@videojs/html/background/skin.css';
import { t } from '../i18n';
import {
  type ClassifiedMedia,
  classifyMedia,
  youtubeEmbedUrl,
  youtubeThumbnail,
} from '../lib/media';
import { useLauncherStore } from '../store';
import s from './MediaOverlay.module.css';

function thumbUrl(item: ClassifiedMedia): string {
  if (item.kind === 'youtube') return youtubeThumbnail(item.id);
  return item.url;
}

export default function MediaOverlay() {
  const [state] = useLauncherStore();
  // Reference to the <background-video> custom element. Its `target` getter
  // exposes the underlying HTMLVideoElement, which we use for play/pause.
  let videoEl: HTMLElement | undefined;

  const currentGame = createMemo(() => {
    const filtered =
      state.onlyGameId !== null
        ? state.games.filter((g) => g.id === state.onlyGameId)
        : state.games.filter((g) => g.categoryId === state.selectedCategoryId);
    return filtered[state.selectedGameIndex];
  });

  const allMedia = createMemo((): ClassifiedMedia[] => {
    const game = currentGame();
    if (!game) return [];
    const items: ClassifiedMedia[] = [];
    if (game.trailerYoutubeId)
      items.push({ kind: 'youtube', id: game.trailerYoutubeId });
    for (const url of game.screenshotUrls) items.push(classifyMedia(url));
    return items;
  });

  const currentItem = createMemo(
    () => allMedia()[state.selectedScreenshotIndex] ?? null,
  );

  const youtubeItem = createMemo(() => {
    const item = currentItem();
    return item?.kind === 'youtube' ? item : undefined;
  });
  const videoItem = createMemo(() => {
    const item = currentItem();
    return item?.kind === 'video' ? item : undefined;
  });
  const imageItem = createMemo(() => {
    const item = currentItem();
    return item?.kind === 'image' ? item : undefined;
  });

  function getNativeVideo(): HTMLVideoElement | null {
    // <background-video> exposes `target: HTMLVideoElement | null`.
    return (
      (videoEl as unknown as { target: HTMLVideoElement | null } | undefined)
        ?.target ?? null
    );
  }

  onMount(() => {
    const handler = (e: Event) => {
      const { action } = (e as CustomEvent).detail as { action: string };
      if (action !== 'play_pause') return;
      const v = getNativeVideo();
      if (!v) return;
      if (v.paused) v.play().catch(() => {});
      else v.pause();
    };
    window.addEventListener('media_input', handler);
    onCleanup(() => window.removeEventListener('media_input', handler));
  });

  return (
    <div class={s.overlay}>
      <div class={s.mainArea}>
        <div class={s.navArrow}>
          <Show when={allMedia().length > 1}>
            <ChevronLeft size={36} />
          </Show>
        </div>

        <div class={s.mediaDisplay}>
          <Show when={youtubeItem()}>
            {(item) => (
              <iframe
                src={youtubeEmbedUrl(item().id, {
                  mute: false,
                  captions: true,
                  captionsLang: 'en',
                })}
                class={s.mediaIframe}
                allow="autoplay; fullscreen"
                title={t('game.trailer')}
              />
            )}
          </Show>
          <Show when={videoItem()}>
            {(item) => (
              <background-video-player class={s.mediaVideo}>
                <background-video-skin>
                  <background-video
                    ref={(el: HTMLElement) => {
                      videoEl = el;
                    }}
                    src={item().url}
                    type={item().mime}
                    autoplay
                    playsinline
                    preload="auto"
                  />
                </background-video-skin>
              </background-video-player>
            )}
          </Show>
          <Show when={imageItem()}>
            {(item) => (
              <img
                src={item().url}
                class={s.mediaImage}
                alt=""
                draggable={false}
              />
            )}
          </Show>
        </div>

        <div class={s.navArrow}>
          <Show when={allMedia().length > 1}>
            <ChevronRight size={36} />
          </Show>
        </div>
      </div>

      <Show when={allMedia().length > 1}>
        <div class={s.bottomRow}>
          <div class={s.thumbnails}>
            <For each={allMedia()}>
              {(item, i) => (
                <div
                  class={s.thumb}
                  classList={{
                    [s.thumbActive]: i() === state.selectedScreenshotIndex,
                  }}
                >
                  <img src={thumbUrl(item)} alt="" draggable={false} />
                  <Show when={item.kind !== 'image'}>
                    <div class={s.playBadge}>
                      <Play size={14} />
                    </div>
                  </Show>
                </div>
              )}
            </For>
          </div>
        </div>
      </Show>
    </div>
  );
}
