#!/usr/bin/env bun
// SPDX-License-Identifier: GPL-3.0-or-later
/**
 * Validates and installs game packages (see docs/game-packages.md).
 *
 *   bun run games:check  <package.zip|folder|games-folder>...
 *   bun run games:import <package.zip|folder> [--games-dir <dir>] [--id <id>] [--force]
 *
 * `games:check` only reports. `games:import` validates, then copies the
 * package to `<games-dir>/<id>/`. The default games dir is `./games` when a
 * `./config.yaml` sits in the working directory (the dev-build lookup),
 * otherwise the launcher's app data `games/` folder.
 *
 * Zip contents are untrusted: they are extracted into a fresh temp dir with
 * the system `unzip`, entries with absolute paths or `..` are refused before
 * extraction, symlinks leading outside the package are refused after it,
 * and nothing from the archive is ever executed.
 */

import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import {
  defaultGamesDir,
  formatReport,
  MANIFEST_FILE,
  type PackageReport,
  validatePackage,
} from './lib/game-package';

interface Args {
  check: boolean;
  force: boolean;
  id?: string;
  gamesDir?: string;
  inputs: string[];
}

function usage(): never {
  console.error(
    'Usage:\n' +
      '  bun run games:check  <package.zip|folder>...\n' +
      '  bun run games:import <package.zip|folder> [--games-dir <dir>] [--id <id>] [--force]',
  );
  process.exit(2);
}

function parseArgs(argv: string[]): Args {
  const args: Args = { check: false, force: false, inputs: [] };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === '--check') args.check = true;
    else if (a === '--force') args.force = true;
    else if (a === '--id') args.id = argv[++i] ?? usage();
    else if (a === '--games-dir') args.gamesDir = argv[++i] ?? usage();
    else if (a === '-h' || a === '--help') usage();
    else if (a.startsWith('--')) {
      console.error(`Unknown option ${a}`);
      usage();
    } else args.inputs.push(a);
  }
  if (args.inputs.length === 0) usage();
  if (!args.check && args.inputs.length > 1) {
    console.error('games:import installs one package at a time.');
    usage();
  }
  return args;
}

/** Junk that archivers add next to the real content. */
const IGNORED_TOP_LEVEL = new Set(['__MACOSX', '.DS_Store', 'Thumbs.db']);

function fail(message: string): never {
  throw new Error(message);
}

/** Refuses archive entries that would land outside the extraction dir. */
export function unsafeZipEntries(entries: string[]): string[] {
  return entries.filter((e) => {
    const norm = e.replace(/\\/g, '/');
    return norm.startsWith('/') || /^[A-Za-z]:/.test(norm) || norm.split('/').includes('..');
  });
}

function extractZip(zip: string): string {
  const list = spawnSync('unzip', ['-Z1', zip], { encoding: 'utf8' });
  if (list.error) fail(`cannot run 'unzip' (${list.error.message}) - install it first`);
  if (list.status !== 0) fail(`'${zip}' is not a readable zip archive: ${list.stderr.trim()}`);
  const entries = list.stdout.split('\n').filter(Boolean);
  const unsafe = unsafeZipEntries(entries);
  if (unsafe.length > 0) fail(`refusing archive with unsafe paths: ${unsafe.join(', ')}`);

  const dest = fs.mkdtempSync(path.join(os.tmpdir(), 'sidelauncher-import-'));
  const out = spawnSync('unzip', ['-q', zip, '-d', dest], { encoding: 'utf8' });
  if (out.status !== 0) {
    fs.rmSync(dest, { recursive: true, force: true });
    fail(`extracting '${zip}' failed: ${out.stderr.trim()}`);
  }
  return dest;
}

/** Symlinks whose target resolves outside `root`. */
function escapingSymlinks(root: string): string[] {
  const realRoot = fs.realpathSync(root);
  const bad: string[] = [];
  const walk = (dir: string) => {
    for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
      const p = path.join(dir, e.name);
      if (e.isSymbolicLink()) {
        let target: string;
        try {
          target = fs.realpathSync(p);
        } catch {
          continue; // dangling link: harmless to copy verbatim
        }
        if (target !== realRoot && !target.startsWith(realRoot + path.sep))
          bad.push(path.relative(root, p));
      } else if (e.isDirectory()) walk(p);
    }
  };
  walk(root);
  return bad;
}

interface Located {
  root: string;
  id: string;
  /** Temp extraction dir to clean up afterwards. */
  temp?: string;
}

/** Finds the package root inside a zip or folder and the id it implies. */
function locate(input: string): Located {
  if (!fs.existsSync(input)) fail(`'${input}' does not exist`);
  const isZip = fs.statSync(input).isFile();
  const base = isZip ? extractZip(input) : path.resolve(input);
  const temp = isZip ? base : undefined;
  try {
    if (isZip) {
      const escaping = escapingSymlinks(base);
      if (escaping.length > 0)
        fail(`refusing symlinks that point outside the package: ${escaping.join(', ')}`);
    }
    if (fs.existsSync(path.join(base, MANIFEST_FILE))) {
      // Zipped flat (contents at the archive root): the zip name is the id.
      const id = isZip ? path.basename(input).replace(/\.zip$/i, '') : path.basename(base);
      return { root: base, id, temp };
    }
    const top = fs
      .readdirSync(base, { withFileTypes: true })
      .filter((e) => !IGNORED_TOP_LEVEL.has(e.name));
    if (
      top.length === 1 &&
      top[0].isDirectory() &&
      fs.existsSync(path.join(base, top[0].name, MANIFEST_FILE))
    ) {
      return { root: path.join(base, top[0].name), id: top[0].name, temp };
    }
    fail(
      `no ${MANIFEST_FILE} found in '${input}' - it must sit at the package root ` +
        '(or inside a single top-level folder named after the game id)',
    );
  } catch (err) {
    if (temp) fs.rmSync(temp, { recursive: true, force: true });
    throw err;
  }
}

/** Copies `root` to `<gamesDir>/<id>` via a temp sibling + rename. */
function install(root: string, id: string, gamesDir: string, force: boolean): string {
  const dest = path.join(gamesDir, id);
  if (fs.existsSync(dest) && !force) {
    fail(`'${dest}' already exists - pass --force to replace it`);
  }
  fs.mkdirSync(gamesDir, { recursive: true });
  const staging = path.join(gamesDir, `.${id}.import-${process.pid}`);
  const old = path.join(gamesDir, `.${id}.old-${process.pid}`);
  fs.rmSync(staging, { recursive: true, force: true });
  fs.cpSync(root, staging, { recursive: true, verbatimSymlinks: true });
  // Files the archiver added that have no business in a package.
  for (const junk of IGNORED_TOP_LEVEL) fs.rmSync(path.join(staging, junk), { recursive: true, force: true });
  if (fs.existsSync(dest)) fs.renameSync(dest, old);
  fs.renameSync(staging, dest);
  fs.rmSync(old, { recursive: true, force: true });
  return dest;
}

/**
 * `games:check games/` checks every package in an installed games folder:
 * a directory without its own manifest expands to its sub-folders that
 * have one.
 */
function expandInputs(inputs: string[]): string[] {
  return inputs.flatMap((input) => {
    if (!fs.existsSync(input) || !fs.statSync(input).isDirectory()) return [input];
    if (fs.existsSync(path.join(input, MANIFEST_FILE))) return [input];
    const packages = fs
      .readdirSync(input, { withFileTypes: true })
      .filter((e) => e.isDirectory() && !e.name.startsWith('.'))
      .map((e) => path.join(input, e.name))
      .filter((dir) => fs.existsSync(path.join(dir, MANIFEST_FILE)))
      .sort();
    return packages.length > 0 ? packages : [input];
  });
}

function run(args: Args): number {
  let exit = 0;
  const inputs = args.check ? expandInputs(args.inputs) : args.inputs;
  for (const input of inputs) {
    let located: Located;
    try {
      located = locate(input);
    } catch (err) {
      console.error(`INVALID  ${input}\n  error:   ${(err as Error).message}`);
      exit = 1;
      continue;
    }
    try {
      const id = args.id ?? located.id;
      const report: PackageReport = validatePackage(located.root, id);
      report.dir = input;
      console.log(formatReport(report));
      if (report.errors.length > 0) {
        exit = 1;
        continue;
      }
      if (args.check) continue;

      const gamesDir = path.resolve(args.gamesDir ?? defaultGamesDir());
      const dest = install(located.root, id, gamesDir, args.force);
      console.log(`\nInstalled to ${dest}`);
      console.log(
        `Add it to a category in config.yaml so it shows up in the carousel:\n\n` +
          `categories:\n  - label: ...\n    games: [..., ${id}]\n\n` +
          'Then restart the launcher.',
      );
    } catch (err) {
      console.error(`  error:   ${(err as Error).message}`);
      exit = 1;
    } finally {
      if (located.temp) fs.rmSync(located.temp, { recursive: true, force: true });
    }
  }
  return exit;
}

if (import.meta.main) {
  process.exit(run(parseArgs(process.argv.slice(2))));
}
