// SPDX-License-Identifier: GPL-3.0-or-later
// The store scaffolds from the first question to the package folder, in this
// process and with the stores' answers made up here.

import { afterEach, beforeEach, describe, expect, it, mock, spyOn } from 'bun:test';
import fs from 'node:fs';
import { acceptDefaults } from '../src/lib/prompt';
import { main } from '../src/main';
import { MINIMAL, makePackage, tempDir, touch } from './helpers';

const PNG = Uint8Array.of(0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0);
const CELESTE = {
  name: 'Celeste',
  developers: ['Maddy Makes Games'],
  release_date: { date: '25 Jan, 2018' },
  screenshots: [{ path_full: 'https://cdn.invalid/1.png' }, { path_full: 'https://cdn.invalid/2' }],
  about_the_game: 'Help Madeline survive her inner demons.',
};

let root: string;
let stdout: string;
let stderr: string;
/** What Steam's API answers for app 504230. */
let steam: unknown;

beforeEach(() => {
  root = tempDir();
  stdout = '';
  stderr = '';
  steam = { 504230: { success: true, data: CELESTE } };
  spyOn(globalThis, 'fetch').mockImplementation((async (url: string) =>
    url.includes('/api/appdetails')
      ? new Response(typeof steam === 'string' ? steam : JSON.stringify(steam))
      : new Response(PNG)) as unknown as typeof fetch);
  spyOn(process.stdout, 'write').mockImplementation((text) => {
    stdout += text;
    return true;
  });
  spyOn(console, 'log').mockImplementation((text) => {
    stdout += `${text}\n`;
  });
  spyOn(console, 'error').mockImplementation((text) => {
    stderr += `${text}\n`;
    if (stderr.length > 10_000) throw new Error('says the same over and over');
  });
});

afterEach(() => {
  mock.restore();
  acceptDefaults(false);
  fs.rmSync(root, { recursive: true, force: true });
});

const runSteam = () => main(['steam', '504230', '--yes', '--out', root]);

describe('steam', () => {
  it('writes a package with every default accepted', async () => {
    expect(await runSteam()).toBe(0);
    expect(fs.readdirSync(`${root}/celeste`).sort()).toEqual([
      'background.png',
      'cover.png',
      'logo.png',
      'manifest.yaml',
      'screenshots',
    ]);
    expect(fs.readdirSync(`${root}/celeste/screenshots`).sort()).toEqual(['1.png', '2.png']);
    expect(stdout).toContain('OK  celeste');
  });

  it('keeps the pictures a folder without a manifest already has', async () => {
    const own = ['cover.webp', 'background.png', 'logo.png', 'screenshots/1.jpg'];
    for (const file of own) touch(`${root}/celeste`, file, 'mine');
    expect(await runSteam()).toBe(0);
    for (const file of own) {
      expect(fs.readFileSync(`${root}/celeste/${file}`, 'utf8')).toBe('mine');
      expect(stdout).toContain(`Keeping ${file}`);
    }
    expect(fs.readdirSync(`${root}/celeste`).length).toBe(5);
    expect(fs.readdirSync(`${root}/celeste/screenshots`).sort()).toEqual(['1.jpg', '2.png']);
  });

  it.each([
    ['is taken', 'Celeste', 'celeste already has a manifest'],
    ['is too long', 'Long '.repeat(20), 'at most 64 characters'],
  ])('fails with --yes when the suggested id %s', async (_, name, message) => {
    makePackage(root, 'celeste', MINIMAL);
    steam = { 504230: { success: true, data: { ...CELESTE, name } } };
    expect(await runSteam()).toBe(1);
    expect(stderr).toContain(message);
    expect(fs.readdirSync(root)).toEqual(['celeste']);
  });
});
