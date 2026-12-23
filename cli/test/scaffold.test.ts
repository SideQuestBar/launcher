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
/** What itch.io answers to `<page>/data.json`. */
let itch: unknown;

beforeEach(() => {
  root = tempDir();
  stdout = '';
  stderr = '';
  steam = { 504230: { success: true, data: CELESTE } };
  itch = { title: 'Climb' };
  const answer = (body: unknown) =>
    new Response(typeof body === 'string' ? body : JSON.stringify(body));
  spyOn(globalThis, 'fetch').mockImplementation((async (url: string) => {
    if (url.includes('/api/appdetails')) return answer(steam);
    if (url.endsWith('/data.json')) return answer(itch);
    return new Response(PNG);
  }) as unknown as typeof fetch);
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

  it.each([
    ['an unknown app', { 504230: { success: false } }],
    ['nothing', 'null'],
    ['an error page', '<!DOCTYPE html><title>Sorry!</title>'],
    ['an app without a name', { 504230: { success: true, data: {} } }],
  ])('says so when the store answers with %s', async (_, body) => {
    steam = body;
    expect(await runSteam()).toBe(1);
    expect(stderr).toStartWith('Steam API returned no data for app 504230');
    expect(stderr.trim().split('\n')).toHaveLength(1);
    expect(fs.readdirSync(root)).toEqual([]);
  });

  it('leaves out characters that do not exist', async () => {
    const about_the_game = 'Climb&#9999999999; the &#x110000;mountain&#33;';
    steam = { 504230: { success: true, data: { ...CELESTE, about_the_game } } };
    expect(await runSteam()).toBe(0);
    expect(fs.readFileSync(`${root}/celeste/manifest.yaml`, 'utf8')).toContain(
      'Climb the mountain!',
    );
  });
});

describe('itch', () => {
  const runItch = () => main(['itch', 'https://studio.itch.io/climb', '--yes', '--out', root]);

  it('writes a package with every default accepted', async () => {
    expect(await runItch()).toBe(0);
    expect(fs.readdirSync(`${root}/climb`)).toContain('manifest.yaml');
  });

  it.each([
    ['nothing', 'null'],
    ['an error page', '<!DOCTYPE html><title>Sorry!</title>'],
    ['an error', { errors: ['invalid game'] }],
    ['a page without a title', { title: 5 }],
  ])('says so when the page answers with %s', async (_, body) => {
    itch = body;
    expect(await runItch()).toBe(1);
    expect(stderr).toStartWith('itch.io has no public game page at https://studio.itch.io/climb');
    expect(stderr.trim().split('\n')).toHaveLength(1);
    expect(fs.readdirSync(root)).toEqual([]);
  });
});

it('prints the message of a failure nobody expected, without a stack trace', async () => {
  spyOn(fs, 'existsSync').mockImplementation(() => {
    throw new Error('EIO: i/o error');
  });
  expect(await main(['check', root])).toBe(1);
  expect(stderr).toBe('EIO: i/o error\n');
});
