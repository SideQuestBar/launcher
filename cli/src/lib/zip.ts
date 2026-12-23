// SPDX-License-Identifier: GPL-3.0-or-later
// Zip reading and writing without a system `unzip` (which Windows lacks).
//
// Both directions use the zip API of `node:zlib`. `Bun.Archive` would
// follow symlinks when packing and store a copy of every `libfoo.so ->
// libfoo.so.1` a Linux game ships, and its `extract()` cannot open the files
// it creates under wine, so it is not trusted with the Windows builds the
// studios use. Entries are streamed from and to disk, so a multi-gigabyte
// package never has to fit in memory, and each CRC-32 is checked on the way
// out.

import fs from 'node:fs';
import path from 'node:path';
import { createZipArchive, ZipEntry, ZipFile } from 'node:zlib';
import { removeWhenStopped } from './signals';

// The zip API of `node:zlib` is marked experimental and says so on stderr the
// first time it is used, which tells the CLI's users nothing they can act on.
const printWarning = process.listeners('warning');
process.removeAllListeners('warning');
process.on('warning', (warning) => {
  if (warning.name === 'ExperimentalWarning' && warning.message.includes('ZIP')) return;
  for (const listener of printWarning) listener(warning);
});

export interface ZipItem {
  /** Path inside the archive, forward slashes, as stored. */
  name: string;
  isDirectory: boolean;
  isSymlink: boolean;
  /** Unix permission bits, or 0 when the archiver recorded none. */
  mode: number;
  method: number;
  /** Where a symlink points, as stored. */
  target?: string;
}

/** Refuses archive entries that would land outside the extraction dir. */
export function unsafeZipPaths(names: string[]): string[] {
  return names.filter((e) => {
    const norm = e.replace(/\\/g, '/');
    return norm.startsWith('/') || /^[A-Za-z]:/.test(norm) || norm.split('/').includes('..');
  });
}

/** As many symlinks as Linux follows before it gives up. */
const MAX_SYMLINKS = 40;

/**
 * Refuses a symlink of the package that leaves it. The path alone doesn't
 * tell: after `x/up -> ..`, `x/up/..` is the folder above `x`. So this follows
 * every symlink on the way (`links`: path in the package -> target), like the
 * system will.
 */
function checkSymlink(links: Map<string, string>, link: string): void {
  const refuse = (why: string) =>
    new Error(`refusing symlink '${link}' -> '${links.get(link)}' that ${why}`);
  let followed = 0;
  const follow = (folder: string[], target: string): string[] => {
    if (target.startsWith('/')) throw refuse('points outside the package');
    if (++followed > MAX_SYMLINKS) throw refuse('leads in a circle');
    let at = folder;
    for (const part of target.split('/')) {
      if (part === '' || part === '.') continue;
      if (part === '..') {
        if (at.length === 0) throw refuse('points outside the package');
        at = at.slice(0, -1);
        continue;
      }
      const next = [...at, part];
      const via = links.get(next.join('/'));
      at = via === undefined ? next : follow(at, via);
    }
    return at;
  };
  follow(link.split('/').slice(0, -1), links.get(link) ?? '');
}

/** The entry's path as it ends up on disk: `./a//b/` is `a/b`. */
function entryPath(name: string): string {
  return name
    .split('/')
    .filter((part) => part !== '' && part !== '.')
    .join('/');
}

/** Refuses symlinks that leave the package, and entries that would be written through one. */
function checkSymlinks(items: ZipItem[]): void {
  const isLink = (item: ZipItem) => item.isSymlink && !item.isDirectory;
  const links = new Map(
    items.filter(isLink).map((item) => [entryPath(item.name), item.target ?? '']),
  );
  for (const link of links.keys()) checkSymlink(links, link);
  for (const item of items) {
    const parts = entryPath(item.name).split('/');
    for (let n = isLink(item) ? parts.length - 1 : parts.length; n > 0; n--) {
      const parent = parts.slice(0, n).join('/');
      if (links.has(parent))
        throw new Error(`refusing '${item.name}' stored inside the symlink '${parent}'`);
    }
  }
}

async function describe(entry: ZipEntry): Promise<ZipItem> {
  return {
    name: entry.name,
    isDirectory: entry.isDirectory,
    isSymlink: entry.isSymlink,
    mode: entry.mode,
    method: entry.method,
    target: entry.isSymlink ? (await entry.content({ maxSize: 4096 })).toString() : undefined,
  };
}

/** Lists the archive's entries from its central directory. */
export async function listZip(zipPath: string): Promise<ZipItem[]> {
  const zip = await ZipFile.open(zipPath);
  try {
    const items: ZipItem[] = [];
    for (const entry of zip.valuesSync()) items.push(await describe(entry));
    return items;
  } finally {
    await zip.close();
  }
}

export interface ExtractOptions {
  /** Called for entries that were skipped rather than extracted. */
  onSkip?: (message: string) => void;
}

/**
 * Extracts `zipPath` into `dest`, a folder nobody else has put anything in.
 * Refuses absolute paths, `..` hops, symlinks that point outside the archive
 * and entries inside a symlink before writing anything; Unix mode bits are
 * restored on POSIX so packaged executables stay executable.
 */
export async function extractZip(
  zipPath: string,
  dest: string,
  options: ExtractOptions = {},
): Promise<void> {
  const zip = await ZipFile.open(zipPath);
  try {
    const entries = [...zip.valuesSync()];
    const items: ZipItem[] = [];
    for (const entry of entries) items.push(await describe(entry));

    const unsafe = unsafeZipPaths(items.map((e) => e.name));
    if (unsafe.length > 0)
      throw new Error(`refusing archive with unsafe paths: ${unsafe.join(', ')}`);
    checkSymlinks(items);

    fs.mkdirSync(dest, { recursive: true });
    const symlinks: { item: ZipItem; target: string }[] = [];
    for (const [i, entry] of entries.entries()) {
      const item = items[i];
      const target = path.join(dest, entryPath(item.name));
      if (item.isDirectory) {
        fs.mkdirSync(target, { recursive: true });
        continue;
      }
      fs.mkdirSync(path.dirname(target), { recursive: true });
      if (item.isSymlink) {
        symlinks.push({ item, target });
        continue;
      }
      const sink = Bun.file(target).writer();
      try {
        // Only an awaited write reports a full disk; `end()` doesn't.
        for await (const chunk of entry.contentIterator()) await sink.write(chunk);
      } finally {
        await sink.end();
      }
      if (process.platform !== 'win32' && item.mode) fs.chmodSync(target, item.mode & 0o777);
      fs.utimesSync(target, entry.modified, entry.modified);
    }
    // Last, so that no file is ever written through one.
    for (const { item, target } of symlinks) {
      if (process.platform === 'win32') {
        options.onSkip?.(`skipped symlink ${item.name} (not supported on Windows)`);
        continue;
      }
      fs.rmSync(target, { force: true });
      fs.symlinkSync(item.target ?? '', target);
    }
  } finally {
    await zip.close();
  }
}

export interface PackOptions {
  /** Folder name the entries are placed under inside the archive. */
  prefix: string;
  /** Returns false for paths (relative to `root`) that should be left out. */
  include?: (relativePath: string, name: string) => boolean;
  /** Stores files uncompressed instead of deflating them. */
  store?: boolean;
}

interface Walked {
  rel: string;
  full: string;
  kind: 'dir' | 'file' | 'link';
  stat: fs.Stats;
}

function walk(root: string, include: PackOptions['include']): Walked[] {
  const out: Walked[] = [];
  const visit = (dir: string, relDir: string) => {
    const names = fs.readdirSync(dir).sort();
    for (const name of names) {
      const rel = relDir ? `${relDir}/${name}` : name;
      if (include && !include(rel, name)) continue;
      const full = path.join(dir, name);
      const stat = fs.lstatSync(full);
      if (stat.isSymbolicLink()) out.push({ rel, full, kind: 'link', stat });
      else if (stat.isDirectory()) {
        out.push({ rel, full, kind: 'dir', stat });
        visit(full, rel);
      } else if (stat.isFile()) out.push({ rel, full, kind: 'file', stat });
    }
  };
  visit(root, '');
  return out;
}

/**
 * Zips `root` into `outPath`, keeping Unix modes and symlinks. Refuses the
 * symlinks `extractZip` would refuse: nobody could install the zip.
 */
export async function writeZip(
  root: string,
  outPath: string,
  options: PackOptions,
): Promise<number> {
  const items = walk(root, options.include);
  const links = new Map<string, string>();
  for (const { rel, full, kind } of items)
    if (kind === 'link') links.set(rel, fs.readlinkSync(full).split(path.sep).join('/'));
  for (const link of links.keys()) checkSymlink(links, link);
  const prefix = options.prefix ? `${options.prefix.replace(/\/+$/, '')}/` : '';
  const method = options.store ? 'store' : 'deflate';

  async function* entries() {
    for (const item of items) {
      const name = `${prefix}${item.rel}`;
      const meta = { mode: item.stat.mode & 0o777, modified: item.stat.mtime };
      if (item.kind === 'dir') yield ZipEntry.createSync(`${name}/`, new Uint8Array(0), meta);
      else if (item.kind === 'link')
        yield ZipEntry.createSymlink(name, links.get(item.rel) ?? '', meta);
      else yield ZipEntry.createStream(name, Bun.file(item.full).stream(), { ...meta, method });
    }
  }

  // Under another name first: an earlier zip stays as it is until this one is
  // whole, and a shorter one written over it would keep the earlier one's end.
  const temp = `${outPath}.${process.pid}.tmp`;
  const done = removeWhenStopped(temp);
  try {
    fs.rmSync(temp, { force: true });
    const sink = Bun.file(temp).writer();
    try {
      for await (const chunk of createZipArchive(entries())) await sink.write(chunk);
    } finally {
      await sink.end();
    }
    fs.renameSync(temp, outPath);
  } catch (err) {
    fs.rmSync(temp, { force: true });
    throw err;
  } finally {
    done();
  }
  return items.length;
}
