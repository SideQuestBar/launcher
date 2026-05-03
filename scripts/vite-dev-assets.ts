// SPDX-License-Identifier: GPL-3.0-or-later
// Dev-server stand-in for the `game-asset://` / `app-asset://` schemes.
//
// WebKitGTK 2.54 refuses to display custom-scheme images on a page served
// over http:// (https://github.com/tauri-apps/tauri/issues/16201), which is
// exactly what `tauri dev` does with the Vite server. In dev builds the
// frontend rewrites asset URLs onto DEV_ASSET_PREFIX (see `src/lib/media.ts`)
// and this middleware serves them same-origin. Production builds load the
// page from tauri://localhost and keep using the Rust scheme handlers.
//
// Like the backend, game assets come from the `games/` folder next to the
// config the launcher actually loads: `./games` when a dev `./config.yaml`
// sits in the working directory, otherwise `<appDataDir>/games`.

import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import type { Plugin } from 'vite';

// Must match DEV_ASSET_PREFIX in src/lib/media.ts.
export const DEV_ASSET_PREFIX = '/__app-data';

// Mirrors `asset_mime_type` in src-tauri/src/lib.rs: only media is served, so
// config.yaml (MQTT credentials), playtime.json and logs stay unreachable.
const MIME_TYPES: Record<string, string> = {
  '.png': 'image/png',
  '.jpg': 'image/jpeg',
  '.jpeg': 'image/jpeg',
  '.gif': 'image/gif',
  '.webp': 'image/webp',
  '.avif': 'image/avif',
  '.bmp': 'image/bmp',
  '.svg': 'image/svg+xml',
};

export type DevAssetResult = { status: 200; file: string; mime: string } | { status: number };

/**
 * Same directory Tauri's `app_data_dir()` resolves to on Linux:
 * `$XDG_DATA_HOME/<identifier>`, falling back to `~/.local/share/<identifier>`.
 */
export function appDataDir(
  identifier: string,
  env: NodeJS.ProcessEnv = process.env,
  home: string = os.homedir(),
): string {
  const xdg = env.XDG_DATA_HOME;
  const dataHome = xdg && path.isAbsolute(xdg) ? xdg : path.join(home, '.local', 'share');
  return path.join(dataHome, identifier);
}

/** Mirrors `config::games_dir` + the dev-build `./config.yaml` lookup. */
export function devGamesDir(appData: string, cwd: string = process.cwd()): string {
  return fs.existsSync(path.join(cwd, 'config.yaml'))
    ? path.join(cwd, 'games')
    : path.join(appData, 'games');
}

/**
 * Picks the base directory for a request relative to the mount point:
 * `/games/<id>/<file>` resolves under that one package folder (like the
 * Rust handler, so a symlink can't reach a sibling package), anything else
 * under the app data root (`app-asset://`).
 */
export function routeDevAsset(
  appData: string,
  gamesDir: string,
  requestUrl: string,
): DevAssetResult {
  if (!requestUrl.startsWith('/games/')) return resolveDevAsset(appData, requestUrl);
  // The id alphabet of `is_valid_game_id` in games.rs.
  const m = /^\/games\/([A-Za-z0-9][A-Za-z0-9._-]{0,63})(\/.+)$/.exec(requestUrl);
  return m ? resolveDevAsset(path.join(gamesDir, m[1]), m[2]) : { status: 403 };
}

/** `requestUrl` is relative to the base dir, e.g. `/celeste/cover.jpg`. */
export function resolveDevAsset(baseDir: string, requestUrl: string): DevAssetResult {
  let relative: string;
  try {
    relative = decodeURIComponent(new URL(requestUrl, 'http://dev.invalid').pathname);
  } catch {
    return { status: 400 };
  }
  if (relative.includes('\0')) return { status: 400 };
  // Checked after decoding: `%2F` can turn `..%2Fconfig.yaml` into a parent hop.
  if (relative.split(/[/\\]/).includes('..')) return { status: 403 };

  const mime = MIME_TYPES[path.extname(relative).toLowerCase()];
  if (!mime) return { status: 403 };

  let realBase: string;
  let realFile: string;
  try {
    realBase = fs.realpathSync(baseDir);
    realFile = fs.realpathSync(path.join(baseDir, relative));
  } catch {
    return { status: 404 };
  }
  // A symlink inside the app data dir must not lead back out of it.
  if (!realFile.startsWith(realBase + path.sep)) return { status: 403 };
  if (!fs.statSync(realFile).isFile()) return { status: 404 };
  return { status: 200, file: realFile, mime };
}

export function devAssets(identifier: string): Plugin {
  return {
    name: 'sidelauncher-dev-assets',
    apply: 'serve',
    configureServer(server) {
      const baseDir = appDataDir(identifier);
      const gamesDir = devGamesDir(baseDir);
      server.config.logger.info(`dev assets: games from ${gamesDir}`);
      server.middlewares.use(DEV_ASSET_PREFIX, (req, res) => {
        const result = routeDevAsset(baseDir, gamesDir, req.url ?? '/');
        if (!('file' in result)) {
          server.config.logger.warn(`dev assets: ${result.status} for ${req.originalUrl}`);
          res.statusCode = result.status;
          res.end();
          return;
        }
        // Same hardening headers as the Rust handler (an SVG can carry script).
        res.setHeader('Content-Type', result.mime);
        res.setHeader('X-Content-Type-Options', 'nosniff');
        res.setHeader('Content-Security-Policy', "default-src 'none'; sandbox");
        fs.createReadStream(result.file).pipe(res);
      });
    },
  };
}
