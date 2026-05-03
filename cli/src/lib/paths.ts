// SPDX-License-Identifier: GPL-3.0-or-later
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

export const APP_ID = 'bar.side-quest.launcher';

/** Junk that archivers add next to the real content. */
export const IGNORED_NAMES = new Set(['__MACOSX', '.DS_Store', 'Thumbs.db', 'desktop.ini']);

/**
 * The launcher's app data directory as Tauri resolves it on each platform.
 * The launcher itself only runs on Linux; the other branches let a
 * developer on Windows or macOS keep a local games folder in a sane place.
 */
export function appDataDir(
  platform: NodeJS.Platform = process.platform,
  env: NodeJS.ProcessEnv = process.env,
  home: string = os.homedir(),
): string {
  if (platform === 'win32') {
    return path.join(env.APPDATA ?? path.join(home, 'AppData', 'Roaming'), APP_ID);
  }
  if (platform === 'darwin') return path.join(home, 'Library', 'Application Support', APP_ID);
  const xdg = env.XDG_DATA_HOME;
  const dataHome = xdg && path.isAbsolute(xdg) ? xdg : path.join(home, '.local', 'share');
  return path.join(dataHome, APP_ID);
}

/**
 * Where installed packages live: `./games` when a dev `./config.yaml` sits
 * in the working directory (the launcher's dev-build lookup), otherwise
 * `games/` in the launcher's app data directory.
 */
export function defaultGamesDir(
  cwd: string = process.cwd(),
  platform: NodeJS.Platform = process.platform,
  env: NodeJS.ProcessEnv = process.env,
  home: string = os.homedir(),
): string {
  if (fs.existsSync(path.join(cwd, 'config.yaml'))) return path.join(cwd, 'games');
  return path.join(appDataDir(platform, env, home), 'games');
}

/**
 * Where a freshly scaffolded package goes: next to a dev `./config.yaml`
 * when there is one, otherwise the working directory itself.
 */
export function defaultScaffoldDir(cwd: string = process.cwd()): string {
  return fs.existsSync(path.join(cwd, 'config.yaml')) ? path.join(cwd, 'games') : cwd;
}

export function expandTilde(p: string, home: string = os.homedir()): string {
  return p.startsWith('~/') ? path.join(home, p.slice(2)) : p;
}
