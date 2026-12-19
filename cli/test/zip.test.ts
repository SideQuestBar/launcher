// SPDX-License-Identifier: GPL-3.0-or-later
// Zip round trip: modes, symlinks and the paths that must be refused.

import { afterEach, beforeEach, describe, expect, it } from 'bun:test';
import fs from 'node:fs';
import path from 'node:path';
import { createZipArchiveSync, ZipEntry } from 'node:zlib';
import { extractZip, listZip, unsafeZipPaths, writeZip } from '../src/lib/zip';
import { tempDir, touch } from './helpers';

let root: string;

beforeEach(() => {
  root = tempDir();
});

afterEach(() => {
  fs.rmSync(root, { recursive: true, force: true });
});

const posixOnly = it.skipIf(process.platform === 'win32');

describe('zip', () => {
  it('round-trips a tree with a top-level prefix', async () => {
    const src = path.join(root, 'src');
    touch(src, 'manifest.yaml', 'title: x');
    touch(src, 'screenshots/1.jpg', new Uint8Array(70_000).fill(7));
    touch(src, 'empty/.keep', '');
    fs.utimesSync(path.join(src, 'manifest.yaml'), new Date(2020, 0, 1), new Date(2020, 0, 1));
    const out = path.join(root, 'out.zip');
    const count = await writeZip(src, out, { prefix: 'my-game', include: () => true });
    expect(count).toBe(5);

    const entries = await listZip(out);
    expect(entries.map((e) => e.name).sort()).toEqual([
      'my-game/empty/',
      'my-game/empty/.keep',
      'my-game/manifest.yaml',
      'my-game/screenshots/',
      'my-game/screenshots/1.jpg',
    ]);
    expect(entries.find((e) => e.name === 'my-game/screenshots/')?.isDirectory).toBe(true);

    const dest = path.join(root, 'dest');
    await extractZip(out, dest);
    expect(fs.readFileSync(path.join(dest, 'my-game/manifest.yaml'), 'utf8')).toBe('title: x');
    const big = fs.readFileSync(path.join(dest, 'my-game/screenshots/1.jpg'));
    expect(big.length).toBe(70_000);
    expect(big.every((b) => b === 7)).toBe(true);
    expect(fs.readFileSync(path.join(dest, 'my-game/empty/.keep')).length).toBe(0);
    expect(fs.statSync(path.join(dest, 'my-game/manifest.yaml')).mtime.getFullYear()).toBe(2020);
  });

  it('stores files uncompressed with store', async () => {
    const src = path.join(root, 'src');
    touch(src, 'a.bin', new Uint8Array(1000).fill(1));
    const out = path.join(root, 'out.zip');
    await writeZip(src, out, { prefix: 'p', store: true });
    const [entry] = await listZip(out);
    expect(entry.method).toBe(0);
    const dest = path.join(root, 'dest');
    await extractZip(out, dest);
    expect(fs.readFileSync(path.join(dest, 'p/a.bin')).length).toBe(1000);
  });

  posixOnly('keeps executable bits and in-package symlinks', async () => {
    const src = path.join(root, 'src');
    const exe = touch(src, 'bin/game', '#!/bin/sh\n');
    fs.chmodSync(exe, 0o755);
    fs.symlinkSync('game', path.join(src, 'bin/alias'));
    const out = path.join(root, 'out.zip');
    await writeZip(src, out, { prefix: 'g' });

    const entries = await listZip(out);
    expect((entries.find((e) => e.name === 'g/bin/game')?.mode ?? 0) & 0o111).toBeTruthy();
    expect(entries.find((e) => e.name === 'g/bin/alias')).toMatchObject({
      isSymlink: true,
      target: 'game',
    });

    const dest = path.join(root, 'dest');
    await extractZip(out, dest);
    expect(fs.statSync(path.join(dest, 'g/bin/game')).mode & 0o111).toBeTruthy();
    expect(fs.readlinkSync(path.join(dest, 'g/bin/alias'))).toBe('game');
  });

  posixOnly('refuses symlinks that escape the package', async () => {
    const src = path.join(root, 'src');
    touch(src, 'manifest.yaml');
    fs.symlinkSync('../../etc/passwd', path.join(src, 'evil'));
    const out = path.join(root, 'out.zip');
    await writeZip(src, out, { prefix: 'g' });
    await expect(extractZip(out, path.join(root, 'dest'))).rejects.toThrow(/points outside/);
    expect(fs.existsSync(path.join(root, 'dest', 'g', 'manifest.yaml'))).toBe(false);
  });

  it('refuses archives with absolute or parent-hopping paths', async () => {
    const out = path.join(root, 'evil.zip');
    const entries = [
      ZipEntry.createSync('../x.txt', new Uint8Array([1])),
      ZipEntry.createSync('ok.txt', new Uint8Array([2])),
    ];
    fs.writeFileSync(out, Buffer.concat([...createZipArchiveSync(entries)]));
    await expect(extractZip(out, path.join(root, 'dest'))).rejects.toThrow(/unsafe paths/);
    expect(unsafeZipPaths(['a/b', '../x', 'a/../../b', '/etc/passwd', 'C:\\win', 'a..b'])).toEqual([
      '../x',
      'a/../../b',
      '/etc/passwd',
      'C:\\win',
    ]);
  });

  it('rejects files that are not zip archives', async () => {
    const not = touch(root, 'not.zip', 'hello there this is not a zip file at all');
    await expect(listZip(not)).rejects.toThrow(/invalid ZIP archive/);
  });

  it('skips excluded names while packing', async () => {
    const src = path.join(root, 'src');
    touch(src, 'manifest.yaml');
    touch(src, '.DS_Store');
    touch(src, 'bin/Thumbs.db');
    const out = path.join(root, 'out.zip');
    await writeZip(src, out, {
      prefix: 'g',
      include: (_rel, name) => !['.DS_Store', 'Thumbs.db'].includes(name),
    });
    expect((await listZip(out)).map((e) => e.name).sort()).toEqual(['g/bin/', 'g/manifest.yaml']);
  });
});
