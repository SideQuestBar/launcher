// SPDX-License-Identifier: GPL-3.0-or-later
// Zip round trip: modes, symlinks and the paths that must be refused.

import { afterEach, beforeEach, describe, expect, it, spyOn } from 'bun:test';
import fs from 'node:fs';
import path from 'node:path';
import { createZipArchiveSync, ZipEntry } from 'node:zlib';
import { cleanup, locate } from '../src/lib/locate';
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

/** A zip no archiver would write, entries in the given order. */
function craft(...entries: ZipEntry[]): string {
  const out = path.join(root, 'crafted.zip');
  fs.writeFileSync(out, Buffer.concat([...createZipArchiveSync(entries)]));
  return out;
}
const file = (name: string, text = 'x') => ZipEntry.createSync(name, Buffer.from(text));
const folder = (name: string) => ZipEntry.createSync(name, Buffer.alloc(0));
const link = (name: string, target: string) => ZipEntry.createSymlink(name, target);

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

  it('leaves nothing of a larger zip it replaces', async () => {
    const src = path.join(root, 'src');
    touch(src, 'a.txt');
    const big = touch(src, 'big.bin', new Uint8Array(50_000));
    const out = path.join(root, 'out.zip');
    await writeZip(src, out, { prefix: 'g', store: true });
    fs.rmSync(big);
    await writeZip(src, out, { prefix: 'g', store: true });
    expect(fs.statSync(out).size).toBeLessThan(1000);
    expect((await listZip(out)).map((e) => e.name)).toEqual(['g/a.txt']);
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

  it('refuses symlinks that escape the package', async () => {
    const zip = craft(file('g/manifest.yaml'), link('g/evil', '../../etc/passwd'));
    await expect(extractZip(zip, path.join(root, 'dest'))).rejects.toThrow(/points outside/);
    expect(fs.existsSync(path.join(root, 'dest', 'g', 'manifest.yaml'))).toBe(false);
  });

  posixOnly.each(['/usr/bin/python3', '../../src/bin/game', 'python3'])(
    "doesn't pack a symlink nobody can install: %s",
    async (target) => {
      const src = path.join(root, 'src');
      touch(src, 'bin/game');
      fs.symlinkSync(target, path.join(src, 'bin/python3'));
      await expect(writeZip(src, path.join(root, 'out.zip'), { prefix: 'g' })).rejects.toThrow(
        `refusing symlink 'bin/python3' -> '${target}'`,
      );
      expect(fs.readdirSync(root)).toEqual(['src']);
    },
  );

  it('refuses a symlink that leaves the package through another symlink', async () => {
    // `g/d/up` is the folder `g`, so `g/d/up/../..` is the one above `dest`,
    // although the path reads like `g`.
    const zip = craft(link('g/d/up', '..'), link('g/out', 'd/up/../..'), file('g/out/pwned.txt'));
    await expect(extractZip(zip, path.join(root, 'dest'))).rejects.toThrow(/points outside/);
    expect(fs.readdirSync(root)).toEqual(['crafted.zip']);
  });

  it('reads a backslash in a symlink as part of a name, like the system does', async () => {
    const zip = craft(folder('g/a\\b/'), link('g/out', 'a\\b/../../..'));
    await expect(extractZip(zip, path.join(root, 'dest'))).rejects.toThrow(/points outside/);
  });

  it('refuses symlinks that lead in a circle', async () => {
    const zip = craft(link('g/a', 'b'), link('g/b', 'a'));
    await expect(extractZip(zip, path.join(root, 'dest'))).rejects.toThrow(/in a circle/);
  });

  it('refuses entries stored below or in place of a symlink', async () => {
    const inside = [
      file('g/data/1.sav'),
      file('./g/data'),
      file('./g//data/1.sav'),
      folder('g/data/sub/'),
    ];
    for (const entry of inside) {
      const zip = craft(file('g/saves/2.sav'), link('g/data', 'saves'), entry);
      await expect(extractZip(zip, path.join(root, 'dest'))).rejects.toThrow(
        /inside the symlink 'g\/data'/,
      );
      expect(fs.existsSync(path.join(root, 'dest'))).toBe(false);
    }
  });

  posixOnly('keeps symlinks that lead to other symlinks of the package', async () => {
    const zip = craft(
      link('g/libfoo.so', 'libfoo.so.1'),
      link('g/libfoo.so.1', './lib/libfoo.so.1.2'),
      link('g/lib', 'lib64'),
      file('g/lib64/libfoo.so.1.2', 'elf'),
      link('g/bin/data', '../lib/../lib64'),
    );
    const dest = path.join(root, 'dest');
    await extractZip(zip, dest);
    expect(fs.readFileSync(path.join(dest, 'g/libfoo.so'), 'utf8')).toBe('elf');
    expect(fs.readFileSync(path.join(dest, 'g/bin/data/libfoo.so.1.2'), 'utf8')).toBe('elf');
  });

  it('refuses archives with absolute or parent-hopping paths', async () => {
    const out = craft(file('../x.txt'), file('ok.txt'));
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

describe.each(['SIGINT', 'SIGTERM', 'SIGHUP'] as const)('stopped by %s', (signal) => {
  const { TMPDIR } = process.env;
  let left: string[] | undefined;
  let exit: ReturnType<typeof spyOn>;

  beforeEach(() => {
    process.env.TMPDIR = root;
    left = undefined;
    exit = spyOn(process, 'exit').mockImplementation((() => {
      left = fs.readdirSync(root);
    }) as unknown as typeof process.exit);
  });

  afterEach(() => {
    exit.mockRestore();
    if (TMPDIR === undefined) delete process.env.TMPDIR;
    else process.env.TMPDIR = TMPDIR;
    expect(process.listenerCount(signal)).toBe(0);
  });

  it('locate leaves no extracted files behind', async () => {
    const extracting = locate(craft(file('g/manifest.yaml')));
    expect(fs.readdirSync(root)).toHaveLength(2);
    process.emit(signal, signal);
    expect(left).toEqual(['crafted.zip']);
    cleanup(await extracting);
  });

  it('writeZip leaves no half a zip behind', async () => {
    const dir = path.join(root, 'game');
    fs.mkdirSync(dir);
    fs.writeFileSync(path.join(dir, 'data.bin'), new Uint8Array(5_000_000));
    const writing = writeZip(dir, path.join(root, 'game.zip'), { prefix: 'game', store: true });
    const stopped = expect(writing).rejects.toThrow();
    for (let i = 0; i < 1000 && fs.readdirSync(root).length < 2; i++) await Bun.sleep(1);
    expect(fs.readdirSync(root)).toHaveLength(2);
    process.emit(signal, signal);
    expect(left).toEqual(['game']);
    await stopped;
  });
});
