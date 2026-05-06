// SPDX-License-Identifier: GPL-3.0-or-later
// Shared media URL classification helpers used by MediaOverlay (and by
// IdleOverlay to skip non-image entries when picking a slideshow background).
//
// Anywhere the launcher accepts a media URL from config (per-game
// `screenshotUrls`, trailer YouTube IDs, etc.) we run it through
// `classifyMedia()` to decide whether to render a YouTube iframe, a Video.JS
// player, or a plain `<img>`.

const YT_URL_RE =
  /(?:youtube\.com\/(?:watch\?(?:.*&)?v=|embed\/|shorts\/)|youtu\.be\/)([\w-]{11})/i;

const VIDEO_EXT_RE = /\.(mp4|webm|ogv|ogg|mov)(\?.*)?$/i;

export type ClassifiedMedia =
  | { kind: 'youtube'; id: string }
  | { kind: 'video'; url: string; mime: string }
  | { kind: 'image'; url: string };

export function extractYoutubeId(url: string): string | null {
  const m = YT_URL_RE.exec(url);
  return m ? m[1] : null;
}

export function inferVideoMime(url: string): string {
  const lower = url.toLowerCase().split('?')[0] ?? url;
  if (lower.endsWith('.webm')) return 'video/webm';
  if (lower.endsWith('.ogv') || lower.endsWith('.ogg')) return 'video/ogg';
  if (lower.endsWith('.mov')) return 'video/quicktime';
  return 'video/mp4';
}

export function classifyMedia(url: string): ClassifiedMedia {
  const ytId = extractYoutubeId(url);
  if (ytId) return { kind: 'youtube', id: ytId };
  if (VIDEO_EXT_RE.test(url))
    return { kind: 'video', url, mime: inferVideoMime(url) };
  return { kind: 'image', url };
}

export const YT_ORIGIN = 'https://www.youtube.com';

interface YoutubeEmbedOpts {
  autoplay?: boolean;
  mute?: boolean;
  controls?: boolean;
  /** Enable the YouTube IFrame API for postMessage events (used by IdleOverlay). */
  jsapi?: boolean;
  /** Force closed captions on. */
  captions?: boolean;
  captionsLang?: string;
}

export function youtubeEmbedUrl(
  id: string,
  opts: YoutubeEmbedOpts = {},
): string {
  const {
    autoplay = true,
    mute = true,
    controls = false,
    jsapi = false,
    captions = false,
    captionsLang = 'en',
  } = opts;
  const params = new URLSearchParams({
    autoplay: autoplay ? '1' : '0',
    mute: mute ? '1' : '0',
    controls: controls ? '1' : '0',
    rel: '0',
    modestbranding: '1',
    playsinline: '1',
  });
  if (jsapi) {
    params.set('enablejsapi', '1');
    params.set('origin', window.location.origin);
  }
  if (captions) {
    params.set('cc_load_policy', '1');
    params.set('cc_lang_pref', captionsLang);
  }
  return `${YT_ORIGIN}/embed/${id}?${params}`;
}

export function youtubeThumbnail(
  id: string,
  quality: 'default' | 'hq' = 'hq',
): string {
  const file = quality === 'hq' ? 'hqdefault' : 'default';
  return `https://img.youtube.com/vi/${id}/${file}.jpg`;
}
