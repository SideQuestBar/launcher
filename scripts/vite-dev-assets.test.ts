// @vitest-environment node
// SPDX-License-Identifier: GPL-3.0-or-later
// Dev-server asset route. Must refuse everything the Rust `game-asset://` /
// `app-asset://` handlers refuse: traversal, symlinks out of the app data
// dir, and non-media files such as config.yaml.

import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { DEV_ASSET_PREFIX as FRONTEND_PREFIX } from '../src/lib/media';
import {
  appDataDir,
  DEV_ASSET_PREFIX,
  devGamesDir,
  resolveDevAsset,
  routeDevAsset,
} from './vite-dev-assets';

describe('appDataDir', () => {
  it('follows XDG_DATA_HOME when it is absolute', () => {
    expect(appDataDir('bar.app', { XDG_DATA_HOME: '/data' }, '/home/u')).toBe('/data/bar.app');
  });

  it('falls back to ~/.local/share without XDG_DATA_HOME or with a relative one', () => {
    expect(appDataDir('bar.app', {}, '/home/u')).toBe('/home/u/.local/share/bar.app');
    expect(appDataDir('bar.app', { XDG_DATA_HOME: 'rel' }, '/home/u')).toBe(
      '/home/u/.local/share/bar.app',
    );
  });
});

describe('resolveDevAsset', () => {
  let base: string;
  let outside: string;

  beforeEach(() => {
    base = fs.mkdtempSync(path.join(os.tmpdir(), 'sidelauncher-assets-'));
    outside = fs.mkdtempSync(path.join(os.tmpdir(), 'sidelauncher-outside-'));
    fs.mkdirSync(path.join(base, 'games', 'celeste'), { recursive: true });
    fs.writeFileSync(path.join(base, 'games', 'celeste', 'cover.JPG'), 'img');
    fs.writeFileSync(path.join(base, 'games', 'my game.png'), 'img');
    fs.writeFileSync(path.join(base, 'config.yaml'), 'mqtt: {password: secret}');
    fs.writeFileSync(path.join(outside, 'secret.png'), 'nope');
  });

  afterEach(() => {
    fs.rmSync(base, { recursive: true, force: true });
    fs.rmSync(outside, { recursive: true, force: true });
  });

  it('serves media files with their mime type, ignoring the query string', () => {
    expect(resolveDevAsset(base, '/games/celeste/cover.JPG?v=2')).toEqual({
      status: 200,
      file: fs.realpathSync(path.join(base, 'games', 'celeste', 'cover.JPG')),
      mime: 'image/jpeg',
    });
  });

  it('decodes percent-encoded paths', () => {
    expect(resolveDevAsset(base, '/games/my%20game.png').status).toBe(200);
  });

  it('refuses non-media files', () => {
    expect(resolveDevAsset(base, '/config.yaml')).toEqual({ status: 403 });
  });

  it('refuses parent hops, including ones hidden behind %2F', () => {
    expect(resolveDevAsset(base, '/games/..%2Fconfig.yaml').status).toBe(403);
    expect(resolveDevAsset(base, '/games/..%2F..%2Fsecret.png').status).toBe(403);
  });

  it('refuses a symlink that leads out of the app data dir', () => {
    fs.symlinkSync(path.join(outside, 'secret.png'), path.join(base, 'games', 'link.png'));
    expect(resolveDevAsset(base, '/games/link.png')).toEqual({ status: 403 });
  });

  it('404s on missing files and directories', () => {
    fs.mkdirSync(path.join(base, 'games', 'dir.png'));
    expect(resolveDevAsset(base, '/games/missing.png')).toEqual({ status: 404 });
    expect(resolveDevAsset(base, '/games/dir.png')).toEqual({ status: 404 });
  });

  it('400s on malformed percent-encoding and NUL bytes', () => {
    expect(resolveDevAsset(base, '/games/%E0%A4%A.png')).toEqual({ status: 400 });
    expect(resolveDevAsset(base, '/games/a%00.png')).toEqual({ status: 400 });
  });
});

describe('games directory routing', () => {
  let appData: string;
  let cwd: string;

  beforeEach(() => {
    appData = fs.mkdtempSync(path.join(os.tmpdir(), 'sidelauncher-appdata-'));
    cwd = fs.mkdtempSync(path.join(os.tmpdir(), 'sidelauncher-cwd-'));
    fs.mkdirSync(path.join(appData, 'games', 'celeste'), { recursive: true });
    fs.writeFileSync(path.join(appData, 'games', 'celeste', 'cover.jpg'), 'appdata');
    fs.writeFileSync(path.join(appData, 'logo.png'), 'logo');
    fs.mkdirSync(path.join(cwd, 'games', 'celeste'), { recursive: true });
    fs.writeFileSync(path.join(cwd, 'games', 'celeste', 'cover.jpg'), 'cwd');
  });

  afterEach(() => {
    fs.rmSync(appData, { recursive: true, force: true });
    fs.rmSync(cwd, { recursive: true, force: true });
  });

  it('uses <appData>/games without a dev config.yaml in the working directory', () => {
    expect(devGamesDir(appData, cwd)).toBe(path.join(appData, 'games'));
  });

  it('follows ./games when ./config.yaml exists, like the backend in dev builds', () => {
    fs.writeFileSync(path.join(cwd, 'config.yaml'), 'categories: []');
    expect(devGamesDir(appData, cwd)).toBe(path.join(cwd, 'games'));
  });

  it('serves /games/... from the games dir and everything else from app data', () => {
    const gamesDir = path.join(cwd, 'games');
    const game = routeDevAsset(appData, gamesDir, '/games/celeste/cover.jpg');
    expect(game).toMatchObject({ status: 200 });
    expect('file' in game && fs.readFileSync(game.file, 'utf8')).toBe('cwd');
    expect(routeDevAsset(appData, gamesDir, '/logo.png')).toMatchObject({ status: 200 });
    // The games root can't be escaped back into the app data dir.
    expect(routeDevAsset(appData, gamesDir, '/games/..%2F..%2Flogo.png').status).toBe(403);
  });

  it('confines /games/<id>/... to that one package folder', () => {
    const gamesDir = path.join(cwd, 'games');
    fs.mkdirSync(path.join(gamesDir, 'evil'));
    fs.symlinkSync(path.join(gamesDir, 'celeste'), path.join(gamesDir, 'evil', 'sibling'));
    expect(routeDevAsset(appData, gamesDir, '/games/evil/sibling/cover.jpg').status).toBe(403);
    expect(routeDevAsset(appData, gamesDir, '/games/.remote-staging/x.jpg').status).toBe(403);
    expect(routeDevAsset(appData, gamesDir, '/games/celeste').status).toBe(403);
  });
});

it('the dev server and the frontend agree on the asset route prefix', () => {
  expect(DEV_ASSET_PREFIX).toBe(FRONTEND_PREFIX);
});
