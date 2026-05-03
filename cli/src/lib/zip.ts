// SPDX-License-Identifier: GPL-3.0-or-later
// Zip reading and writing without a system `unzip` (which Windows lacks).
//
// Bun has no zip API (Bun.Archive is tar-only), so the central directory is
// parsed here - it carries the Unix mode bits that make a packaged game
// executable, which the usual JS zip helpers drop - and `fflate` does the
// (de)compression. Each entry is streamed through `Bun.file(...).slice()`
// and a `FileSink`, so a multi-gigabyte game package never has to fit in
// memory.

import fs from 'node:fs';
import path from 'node:path';
import { Inflate, Zip, ZipDeflate, ZipPassThrough } from 'fflate';

export interface ZipEntry {
  /** Path inside the archive, forward slashes, as stored. */
  name: string;
  isDirectory: boolean;
  isSymlink: boolean;
  /** Unix permission bits, or 0 when the archiver recorded none. */
  mode: number;
  method: number;
  encrypted: boolean;
  compressedSize: number;
  size: number;
  headerOffset: number;
}

const SIG_LOCAL = 0x04034b50;
const SIG_CENTRAL = 0x02014b50;
const SIG_EOCD = 0x06054b50;
const SIG_EOCD64 = 0x06064b50;
const SIG_EOCD64_LOCATOR = 0x07064b50;
const EOCD_MIN = 22;
const OS_UNIX = 3;
const S_IFMT = 0o170000;
const S_IFREG = 0o100000;
const S_IFDIR = 0o040000;
const S_IFLNK = 0o120000;
const MSDOS_DIR = 0x10;

type Bytes = { view: DataView; bytes: Uint8Array };

async function slice(file: Bun.BunFile, start: number, end: number): Promise<Bytes> {
  const bytes = new Uint8Array(await file.slice(start, end).arrayBuffer());
  return { bytes, view: new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength) };
}

const u16 = (v: DataView, o: number) => v.getUint16(o, true);
const u32 = (v: DataView, o: number) => v.getUint32(o, true);
const u64 = (v: DataView, o: number) => Number(v.getBigUint64(o, true));

/** Refuses archive entries that would land outside the extraction dir. */
export function unsafeZipPaths(names: string[]): string[] {
  return names.filter((e) => {
    const norm = e.replace(/\\/g, '/');
    return norm.startsWith('/') || /^[A-Za-z]:/.test(norm) || norm.split('/').includes('..');
  });
}

/** Lists the archive's entries from its central directory. */
export async function listZip(file: Bun.BunFile): Promise<ZipEntry[]> {
  const size = file.size;
  if (size < EOCD_MIN) throw new Error('not a zip archive');
  const tailStart = Math.max(0, size - (EOCD_MIN + 0xffff));
  const tail = await slice(file, tailStart, size);
  let eocd = -1;
  for (let i = tail.bytes.length - EOCD_MIN; i >= 0; i--) {
    if (u32(tail.view, i) === SIG_EOCD) {
      eocd = i;
      break;
    }
  }
  if (eocd < 0) throw new Error('not a zip archive (no end-of-central-directory record)');

  let count = u16(tail.view, eocd + 10);
  let cdSize = u32(tail.view, eocd + 12);
  let cdOffset = u32(tail.view, eocd + 16);
  if (count === 0xffff || cdSize === 0xffffffff || cdOffset === 0xffffffff) {
    const loc = eocd - 20;
    if (loc < 0 || u32(tail.view, loc) !== SIG_EOCD64_LOCATOR)
      throw new Error('zip64 archive without a locator record');
    const recOffset = u64(tail.view, loc + 8);
    const rec = await slice(file, recOffset, recOffset + 56);
    if (u32(rec.view, 0) !== SIG_EOCD64)
      throw new Error('corrupt zip64 end-of-central-directory record');
    count = u64(rec.view, 32);
    cdSize = u64(rec.view, 40);
    cdOffset = u64(rec.view, 48);
  }

  const cd = await slice(file, cdOffset, cdOffset + cdSize);
  const decoder = new TextDecoder();
  const entries: ZipEntry[] = [];
  let p = 0;
  for (let i = 0; i < count; i++) {
    if (p + 46 > cd.bytes.length || u32(cd.view, p) !== SIG_CENTRAL)
      throw new Error('corrupt central directory');
    const madeByOs = cd.bytes[p + 5];
    const flags = u16(cd.view, p + 8);
    const method = u16(cd.view, p + 10);
    let compressedSize = u32(cd.view, p + 20);
    let size = u32(cd.view, p + 24);
    const nameLen = u16(cd.view, p + 28);
    const extraLen = u16(cd.view, p + 30);
    const commentLen = u16(cd.view, p + 32);
    const externalAttrs = u32(cd.view, p + 38);
    let headerOffset = u32(cd.view, p + 42);
    const name = decoder.decode(cd.bytes.subarray(p + 46, p + 46 + nameLen));

    let ep = p + 46 + nameLen;
    const extraEnd = ep + extraLen;
    while (ep + 4 <= extraEnd) {
      const id = u16(cd.view, ep);
      const len = u16(cd.view, ep + 2);
      if (id === 0x0001) {
        let q = ep + 4;
        if (size === 0xffffffff) {
          size = u64(cd.view, q);
          q += 8;
        }
        if (compressedSize === 0xffffffff) {
          compressedSize = u64(cd.view, q);
          q += 8;
        }
        if (headerOffset === 0xffffffff) headerOffset = u64(cd.view, q);
      }
      ep += 4 + len;
    }

    const unixMode = madeByOs === OS_UNIX ? externalAttrs >>> 16 : 0;
    const isSymlink = (unixMode & S_IFMT) === S_IFLNK;
    const isDirectory =
      !isSymlink &&
      (name.endsWith('/') || (unixMode & S_IFMT) === S_IFDIR || (externalAttrs & MSDOS_DIR) !== 0);
    entries.push({
      name,
      isDirectory,
      isSymlink,
      mode: unixMode & 0o7777,
      method,
      encrypted: (flags & 1) !== 0,
      compressedSize,
      size,
      headerOffset,
    });
    p += 46 + nameLen + extraLen + commentLen;
  }
  return entries;
}

/** Streams one entry's decompressed bytes to `onChunk`. */
export async function readEntry(
  file: Bun.BunFile,
  entry: ZipEntry,
  onChunk: (chunk: Uint8Array) => void,
): Promise<void> {
  if (entry.encrypted) throw new Error(`'${entry.name}' is encrypted`);
  if (entry.method !== 0 && entry.method !== 8)
    throw new Error(`'${entry.name}' uses unsupported compression method ${entry.method}`);
  const head = await slice(file, entry.headerOffset, entry.headerOffset + 30);
  if (u32(head.view, 0) !== SIG_LOCAL) throw new Error(`corrupt local header for '${entry.name}'`);
  const start = entry.headerOffset + 30 + u16(head.view, 26) + u16(head.view, 28);
  const stream = file.slice(start, start + entry.compressedSize).stream();
  if (entry.method === 0) {
    for await (const chunk of stream) onChunk(chunk);
    return;
  }
  const inflate = new Inflate((chunk) => onChunk(chunk));
  for await (const chunk of stream) inflate.push(chunk);
  inflate.push(new Uint8Array(0), true);
}

export interface ExtractOptions {
  /** Called for entries that were skipped rather than extracted. */
  onSkip?: (message: string) => void;
}

/**
 * Extracts `zipPath` into `dest`. Refuses absolute paths, `..` hops and
 * symlinks that point outside the archive before writing anything; Unix
 * mode bits are restored on POSIX so packaged executables stay executable.
 */
export async function extractZip(
  zipPath: string,
  dest: string,
  options: ExtractOptions = {},
): Promise<ZipEntry[]> {
  const file = Bun.file(zipPath);
  const entries = await listZip(file);
  const unsafe = unsafeZipPaths(entries.map((e) => e.name));
  if (unsafe.length > 0)
    throw new Error(`refusing archive with unsafe paths: ${unsafe.join(', ')}`);

  const decoder = new TextDecoder();
  const links: { entry: ZipEntry; target: string }[] = [];
  for (const entry of entries.filter((e) => e.isSymlink)) {
    let target = '';
    await readEntry(file, entry, (c) => {
      target += decoder.decode(c, { stream: true });
    });
    const resolved = path.posix.normalize(
      path.posix.join(path.posix.dirname(entry.name), target.replace(/\\/g, '/')),
    );
    if (target.startsWith('/') || resolved === '..' || resolved.startsWith('../'))
      throw new Error(
        `refusing symlink '${entry.name}' -> '${target}' that points outside the package`,
      );
    links.push({ entry, target });
  }

  fs.mkdirSync(dest, { recursive: true });
  for (const entry of entries) {
    const target = path.join(dest, ...entry.name.split('/').filter(Boolean));
    if (entry.isDirectory) {
      fs.mkdirSync(target, { recursive: true });
      continue;
    }
    fs.mkdirSync(path.dirname(target), { recursive: true });
    if (entry.isSymlink) {
      const link = links.find((l) => l.entry === entry);
      if (!link) continue;
      if (process.platform === 'win32') {
        options.onSkip?.(`skipped symlink ${entry.name} (not supported on Windows)`);
        continue;
      }
      fs.rmSync(target, { force: true });
      fs.symlinkSync(link.target, target);
      continue;
    }
    const sink = Bun.file(target).writer();
    await readEntry(file, entry, (chunk) => {
      sink.write(chunk);
    });
    await sink.end();
    if (process.platform !== 'win32' && entry.mode) fs.chmodSync(target, entry.mode & 0o777);
  }
  return entries;
}

export interface PackOptions {
  /** Folder name the entries are placed under inside the archive. */
  prefix: string;
  /** Returns false for paths (relative to `root`) that should be left out. */
  include?: (relativePath: string, name: string) => boolean;
  /** Deflate level, 0 stores files uncompressed. */
  level?: 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9;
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

/** Zips `root` into `outPath`, keeping Unix modes and symlinks. */
export async function writeZip(
  root: string,
  outPath: string,
  options: PackOptions,
): Promise<number> {
  const items = walk(root, options.include);
  const sink = Bun.file(outPath).writer();
  let failure: Error | undefined;
  const zip = new Zip((err, chunk) => {
    if (err) failure = err;
    else sink.write(chunk);
  });
  const level = options.level ?? 6;
  const prefix = options.prefix ? `${options.prefix.replace(/\/+$/, '')}/` : '';

  const add = async (item: Walked) => {
    const isFile = item.kind === 'file';
    const name = `${prefix}${item.rel}${item.kind === 'dir' ? '/' : ''}`;
    const entry = isFile && level > 0 ? new ZipDeflate(name, { level }) : new ZipPassThrough(name);
    const perms = item.stat.mode & 0o777;
    const typeBits = item.kind === 'dir' ? S_IFDIR : item.kind === 'link' ? S_IFLNK : S_IFREG;
    entry.os = OS_UNIX;
    entry.attrs = (((typeBits | perms) << 16) | (item.kind === 'dir' ? MSDOS_DIR : 0)) >>> 0;
    entry.mtime = item.stat.mtime;
    zip.add(entry);
    if (item.kind === 'file') {
      for await (const chunk of Bun.file(item.full).stream()) entry.push(chunk);
      entry.push(new Uint8Array(0), true);
    } else if (item.kind === 'link') {
      entry.push(new TextEncoder().encode(fs.readlinkSync(item.full).replace(/\\/g, '/')), true);
    } else {
      entry.push(new Uint8Array(0), true);
    }
    if (failure) throw failure;
  };

  try {
    for (const item of items) await add(item);
    zip.end();
    if (failure) throw failure;
  } catch (err) {
    await sink.end();
    fs.rmSync(outPath, { force: true });
    throw err;
  }
  await sink.end();
  return items.length;
}
