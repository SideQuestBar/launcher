// SPDX-License-Identifier: GPL-3.0-or-later
// Media URL helpers. The launcher currently only renders images - any URL
// from `screenshotUrls` is treated as an image.
//
// Kept as a thin module so callers don't have to import the type from
// inside a component, and so future video/etc. support can re-introduce
// `classifyMedia` without churning every call site.

import type { Game, UiConfig } from '../types';

export interface ClassifiedMedia {
  kind: 'image';
  url: string;
}

export function classifyMedia(url: string): ClassifiedMedia {
  return { kind: 'image', url };
}

// Must match DEV_ASSET_PREFIX in scripts/vite-dev-assets.ts.
export const DEV_ASSET_PREFIX = '/__app-data';

/**
 * In dev builds, maps `game-asset://` / `app-asset://` URLs onto the Vite
 * dev server's same-origin asset route. WebKitGTK 2.54+ won't display
 * custom-scheme images on the http:// dev page; production loads the page
 * from tauri://localhost and keeps the scheme URLs untouched.
 *
 * Mirrors the Rust handlers: `game-asset://` drops its authority (the
 * `games` placeholder) and resolves under `games/`, `app-asset://` keeps
 * authority + path and resolves under the app data root.
 */
export function resolveAssetUrl(url: string, dev: boolean = import.meta.env.DEV): string {
  if (!dev) return url;
  const game = /^game-asset:\/\/[^/?#]*(.*)$/i.exec(url);
  if (game) return `${DEV_ASSET_PREFIX}/games${game[1].startsWith('/') ? '' : '/'}${game[1]}`;
  const app = /^app-asset:\/\/(.*)$/i.exec(url);
  if (app) return `${DEV_ASSET_PREFIX}/${app[1]}`;
  return url;
}

const resolveOptional = (url: string | null | undefined, dev: boolean) =>
  url ? resolveAssetUrl(url, dev) : url;

export function resolveGameAssetUrls(game: Game, dev: boolean = import.meta.env.DEV): Game {
  if (!dev) return game;
  return {
    ...game,
    coverUrl: resolveOptional(game.coverUrl, dev),
    logoUrl: resolveOptional(game.logoUrl, dev),
    backgroundUrl: resolveOptional(game.backgroundUrl, dev),
    screenshotUrls: game.screenshotUrls.map((u) => resolveAssetUrl(u, dev)),
    launchOptions: game.launchOptions.map((o) => ({
      ...o,
      imageUrl: resolveOptional(o.imageUrl, dev) ?? null,
    })),
  };
}

export function resolveUiConfigAssetUrls(
  cfg: UiConfig,
  dev: boolean = import.meta.env.DEV,
): UiConfig {
  if (!dev || !cfg.notch?.image) return cfg;
  return { ...cfg, notch: { ...cfg.notch, image: resolveAssetUrl(cfg.notch.image, dev) } };
}
