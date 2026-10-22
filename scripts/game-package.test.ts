// @vitest-environment node
// SPDX-License-Identifier: GPL-3.0-or-later
// Package validator (mirrors src-tauri/src/games.rs), the YAML emitter and
// the legacy-config migration helpers. Vitest runs under Node, where
// `Bun.YAML` doesn't exist: manifests here are JSON (valid YAML) and are
// parsed with an injected `JSON.parse`.

import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { unsafeZipEntries } from './import-game';
import {
  canonicalControllerKey,
  defaultGamesDir,
  isValidGameId,
  numberedImages,
  slugify,
  validatePackage,
} from './lib/game-package';
import { emitMapping, emitParagraphBlock, scalar } from './lib/yaml-emit';
import { legacyAssetPath, migrateMainConfig, toManifest } from './migrate-config';

const MINIMAL = {
  title: 'Celeste',
  developer: 'Maddy Makes Games',
  players: 1,
  country: 'CA',
  releaseDate: 2018,
  launchers: [{ type: 'steam', appId: 504230 }],
};

let root: string;

beforeEach(() => {
  root = fs.mkdtempSync(path.join(os.tmpdir(), 'sidelauncher-pkg-'));
});

afterEach(() => {
  fs.rmSync(root, { recursive: true, force: true });
});

function pkg(id: string, manifest: unknown): string {
  const dir = path.join(root, id);
  fs.mkdirSync(dir, { recursive: true });
  fs.writeFileSync(path.join(dir, 'manifest.yaml'), JSON.stringify(manifest));
  return dir;
}

function touch(dir: string, rel: string, content = 'x') {
  fs.mkdirSync(path.dirname(path.join(dir, rel)), { recursive: true });
  fs.writeFileSync(path.join(dir, rel), content);
}

const check = (dir: string, id?: string) => validatePackage(dir, id, { parseYaml: JSON.parse });

describe('validatePackage', () => {
  it('accepts a minimal manifest, coercing numeric players / releaseDate', () => {
    const report = check(pkg('celeste', MINIMAL));
    expect(report.errors).toEqual([]);
    // The only complaint is the missing cover.
    expect(report.warnings).toEqual([expect.stringContaining('cover')]);
  });

  it('rejects missing required fields and an empty launcher list', () => {
    const { developer: _, ...noDeveloper } = MINIMAL;
    expect(check(pkg('a', noDeveloper)).errors).toEqual([
      "missing required field 'developer'",
    ]);
    expect(check(pkg('b', { ...MINIMAL, launchers: [] })).errors[0]).toContain('at least one');
    const { launchers: __, ...noLaunchers } = MINIMAL;
    expect(check(pkg('c', noLaunchers)).errors).toEqual(["missing required field 'launchers'"]);
  });

  it('accepts the singular `launcher` alias but not both keys', () => {
    const { launchers, ...rest } = MINIMAL;
    expect(check(pkg('a', { ...rest, launcher: launchers })).errors).toEqual([]);
    expect(check(pkg('b', { ...MINIMAL, launcher: launchers })).errors[0]).toContain('not both');
  });

  it('rejects unknown launcher types and missing type-specific fields', () => {
    const bogus = check(pkg('a', { ...MINIMAL, launchers: [{ type: 'bogus' }] }));
    expect(bogus.errors[0]).toContain('type must be one of');
    const noIso = check(pkg('b', { ...MINIMAL, launchers: [{ type: 'pcsx2' }] }));
    expect(noIso.errors).toEqual(["launchers[1] (pcsx2) needs 'isoPath'"]);
  });

  it('rejects wrongly typed fields the launcher could not parse', () => {
    const report = check(pkg('a', { ...MINIMAL, title: 1942, tags: 'Action', country: [1] }));
    expect(report.errors).toEqual(
      expect.arrayContaining([
        "'title' must be a string",
        "'tags' must be a list of strings",
        "'country' must be a string or a list of strings",
      ]),
    );
  });

  it('warns about unknown keys and non-ISO country codes', () => {
    const report = check(pkg('a', { ...MINIMAL, relaseDate: 2019, country: ['HU', 'Hungary'] }));
    expect(report.errors).toEqual([]);
    expect(report.warnings).toEqual(
      expect.arrayContaining([
        "unknown manifest key 'relaseDate' (ignored)",
        expect.stringContaining("country 'Hungary'"),
      ]),
    );
  });

  it('rejects an invalid folder name', () => {
    expect(check(pkg('bad name', MINIMAL)).errors[0]).toContain('invalid game id');
    expect(check(pkg('ok', MINIMAL), '-nope').errors[0]).toContain('invalid game id');
  });

  it('inventories conventionally named assets', () => {
    const dir = pkg('g', {
      ...MINIMAL,
      launchers: [
        { label: 'Story', description: 'Campaign', type: 'executable', path: 'bin/game' },
        { type: 'executable', path: '/usr/bin/true' },
      ],
      controllerLayout: { a: 'Jump', Start: 'Pause', z: 'Nope', b: '' },
    });
    touch(dir, 'Cover.JPG');
    touch(dir, 'background.png');
    touch(dir, 'screenshots/2.jpg');
    touch(dir, 'screenshots/10.jpg');
    touch(dir, 'screenshots/readme.txt');
    touch(dir, 'launch/1.jpg');
    touch(dir, 'launch/3.jpg');
    touch(dir, 'help.md', '# Rules');
    const report = check(dir);
    expect(report.errors).toEqual([]);
    expect(report.inventory).toMatchObject({
      cover: 'Cover.JPG',
      background: 'background.png',
      screenshots: ['2.jpg', '10.jpg'],
      launchImages: ['1.jpg', undefined],
      helpMd: true,
      controllerKeys: ['a', 'menu'],
    });
    expect(report.warnings).toEqual(
      expect.arrayContaining([
        "unknown controllerLayout key 'z' (ignored)",
        expect.stringContaining('launch/3.jpg does not match'),
        "launch option 2 has no image (launch/2.jpg)",
        "launchers[2] has no 'label' - shown as \"Option 2\"",
        "launchers[1]: path 'bin/game' not found inside the package",
      ]),
    );
  });
});

describe('helpers', () => {
  it('isValidGameId matches the launcher rule', () => {
    expect(isValidGameId('celeste')).toBe(true);
    expect(isValidGameId('Super_Game-2.0')).toBe(true);
    for (const bad of ['', '.hidden', '-dash', 'has space', 'ünïcode', 'a'.repeat(65)]) {
      expect(isValidGameId(bad)).toBe(false);
    }
  });

  it('slugify matches the launcher rule', () => {
    expect(slugify('Retro Classics!')).toBe('retro-classics');
    expect(slugify('  PlayStation 2 ')).toBe('playstation-2');
    expect(slugify('Über Spiele')).toBe('über-spiele');
    expect(slugify('!!!')).toBe('');
  });

  it('canonicalControllerKey folds case and aliases', () => {
    expect(canonicalControllerKey('A')).toBe('a');
    expect(canonicalControllerKey('leftstick')).toBe('leftStick');
    expect(canonicalControllerKey('start')).toBe('menu');
    expect(canonicalControllerKey('Back')).toBe('view');
    expect(canonicalControllerKey('l3')).toBe('leftStickPress');
    expect(canonicalControllerKey('z')).toBeUndefined();
  });

  it('numberedImages prefers .jpg over other extensions for the same number', () => {
    touch(root, 's/1.png');
    touch(root, 's/1.jpg');
    touch(root, 's/3.webp');
    expect([...numberedImages(path.join(root, 's'))]).toEqual([
      [1, '1.jpg'],
      [3, '3.webp'],
    ]);
  });

  it('defaultGamesDir follows a dev ./config.yaml, else the app data dir', () => {
    expect(defaultGamesDir(root, {}, '/home/u')).toBe(
      '/home/u/.local/share/bar.side-quest.launcher/games',
    );
    expect(defaultGamesDir(root, { XDG_DATA_HOME: '/data' }, '/home/u')).toBe(
      '/data/bar.side-quest.launcher/games',
    );
    fs.writeFileSync(path.join(root, 'config.yaml'), '');
    expect(defaultGamesDir(root, {}, '/home/u')).toBe(path.join(root, 'games'));
  });

  it('unsafeZipEntries flags absolute paths and parent hops', () => {
    expect(
      unsafeZipEntries(['punk/manifest.yaml', '../x', 'a/../../b', '/etc/passwd', 'C:\\win', 'a..b']),
    ).toEqual(['../x', 'a/../../b', '/etc/passwd', 'C:\\win']);
  });
});

describe('yaml emitter', () => {
  it('quotes anything that would not survive as a plain scalar', () => {
    expect(scalar('Celeste')).toBe('Celeste');
    expect(scalar("Tony Hawk's Pro Skater")).toBe("Tony Hawk's Pro Skater");
    expect(scalar('2018')).toBe('"2018"');
    expect(scalar('no')).toBe('"no"');
    expect(scalar('a: b')).toBe('"a: b"');
    expect(scalar('https://x.y/z')).toBe('"https://x.y/z"');
    expect(scalar('a, b')).toBe('"a, b"');
    expect(scalar('')).toBe('""');
  });

  it('emits nested mappings and sequences', () => {
    expect(
      emitMapping({ a: 1, list: ['x', 'y z'], nested: { k: true }, empty: [], skip: undefined }),
    ).toEqual(['a: 1', 'list: [x, y z]', 'nested:', '  k: true', 'empty: []']);
  });

  it('wraps paragraphs into a literal block', () => {
    const long = 'word '.repeat(30).trim();
    const lines = emitParagraphBlock('description', [long, 'Two.']);
    expect(lines[0]).toBe('description: |');
    expect(lines.every((l) => l.length <= 90)).toBe(true);
    expect(lines.slice(-2)).toEqual(['', '  Two.']);
  });
});

describe('migrate-config helpers', () => {
  it('maps legacy game-asset URLs onto paths under the old games dir', () => {
    expect(legacyAssetPath('game-asset://games/celeste/cover.jpg')).toBe('celeste/cover.jpg');
    expect(legacyAssetPath('game-asset://games/my%20game/a.png')).toBe('my game/a.png');
    expect(legacyAssetPath('https://example.com/a.png')).toBeNull();
  });

  it('turns an inline game into a manifest with a one-entry launcher list', () => {
    const text = toManifest({
      id: 'celeste',
      title: 'Celeste',
      categoryId: 'arcade',
      developer: 'Maddy Makes Games',
      players: '1',
      country: 'CA',
      releaseDate: '2018',
      tags: ['Indie'],
      launcher: { type: 'steam', appId: 504230 },
      description: ['First.', 'Second.'],
    });
    expect(text).toContain('country: [CA]');
    expect(text).toContain('releaseDate: "2018"');
    expect(text).toContain('description: |\n  First.\n\n  Second.');
    expect(text).toContain('launchers:\n  - type: steam\n    appId: 504230');
    expect(text).not.toContain('categoryId');
    expect(text).not.toContain('id: celeste');
  });

  it('rewrites categories, drops games and collapses ui.languages', () => {
    const warnings: string[] = [];
    const games = [
      { id: 'a', categoryId: 'rpg' },
      { id: 'b', categoryId: 'arcade' },
      { id: 'c', categoryId: 'rpg' },
      { id: 'd', categoryId: 'gone' },
    ];
    const out = migrateMainConfig(
      {
        mqtt: { host: 'h' },
        runners: null,
        ui: { showClock: true, languages: ['de', 'en'] },
        categories: [
          { id: 'rpg', label: 'RPG', sortOrder: 2 },
          { id: 'arcade', label: 'Arcade', sortOrder: 1 },
        ],
        games,
      },
      games,
      warnings,
    );
    expect(out).toEqual({
      mqtt: { host: 'h' },
      ui: { language: 'de', showClock: true },
      categories: [
        { id: 'arcade', label: 'Arcade', games: ['b'] },
        { id: 'rpg', label: 'RPG', games: ['a', 'c'] },
      ],
    });
    expect(warnings).toEqual([
      expect.stringContaining("game 'd'"),
      expect.stringContaining('ui.language: de'),
    ]);
  });
});
