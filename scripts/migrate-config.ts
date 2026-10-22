#!/usr/bin/env bun
// SPDX-License-Identifier: GPL-3.0-or-later
/**
 * Converts a pre-package config.yaml (every game inlined under `games:`)
 * into the current layout: a slim main config plus one `games/<id>/`
 * package per game (docs/game-packages.md).
 *
 *   bun run migrate:config <path/to/config.yaml> [options]
 *
 * Options:
 *   --games-dir <dir>   where packages are written   (default: <config dir>/games)
 *   --assets-dir <dir>  where `game-asset://games/<id>/…` files are read from
 *                       (default: <config dir>/games - the legacy location)
 *   --in-place          overwrite config.yaml (a .bak copy is kept) instead of
 *                       writing config.migrated.yaml next to it
 *   --force             overwrite existing manifest.yaml / help.md files
 *   --dry-run           print the plan, write nothing
 *
 * Asset files are copied (never moved) to their conventional names, so the
 * old files are left behind for you to delete once you're happy. Remote
 * (http/https) asset URLs can't be migrated and are listed at the end.
 * Comments in the old config are not preserved - see config.yaml.example
 * for the documented options.
 */

import fs from 'node:fs';
import path from 'node:path';
import { formatReport, isValidGameId, MANIFEST_FILE, validatePackage } from './lib/game-package';
import { emitMapping, emitParagraphBlock, emitSequence } from './lib/yaml-emit';

interface Options {
  config: string;
  gamesDir?: string;
  assetsDir?: string;
  inPlace: boolean;
  force: boolean;
  dryRun: boolean;
}

type Obj = Record<string, unknown>;

/** Keys the old inline game format understood, mapped in `toManifest`. */
const HANDLED_GAME_KEYS = new Set([
  'id',
  'title',
  'categoryId',
  'developer',
  'publisher',
  'players',
  'country',
  'releaseDate',
  'tags',
  'coverUrl',
  'logoUrl',
  'backgroundUrl',
  'screenshotUrls',
  'qrUrl',
  'qrLabel',
  'launcher',
  'description',
  'helpMd',
]);

function usage(): never {
  console.error(
    'Usage: bun run migrate:config <config.yaml> [--games-dir <dir>] [--assets-dir <dir>] ' +
      '[--in-place] [--force] [--dry-run]',
  );
  process.exit(2);
}

function parseArgs(argv: string[]): Options {
  const opts: Partial<Options> = { inPlace: false, force: false, dryRun: false };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === '--games-dir') opts.gamesDir = argv[++i] ?? usage();
    else if (a === '--assets-dir') opts.assetsDir = argv[++i] ?? usage();
    else if (a === '--in-place') opts.inPlace = true;
    else if (a === '--force') opts.force = true;
    else if (a === '--dry-run') opts.dryRun = true;
    else if (a === '-h' || a === '--help' || a.startsWith('--')) usage();
    else if (opts.config) usage();
    else opts.config = a;
  }
  if (!opts.config) usage();
  return opts as Options;
}

const isObj = (v: unknown): v is Obj => typeof v === 'object' && v !== null && !Array.isArray(v);
const str = (v: unknown): string | undefined =>
  typeof v === 'string' ? v : typeof v === 'number' ? String(v) : undefined;

/**
 * `game-asset://games/<id>/cover.jpg` → `<id>/cover.jpg` (the authority is a
 * placeholder the old handler dropped). `null` for non-local URLs.
 */
export function legacyAssetPath(url: string): string | null {
  const m = /^game-asset:\/\/[^/?#]*\/?([^?#]*)/i.exec(url);
  if (!m) return null;
  try {
    return decodeURIComponent(m[1]);
  } catch {
    return m[1];
  }
}

interface AssetCopy {
  from: string;
  /** Path relative to the package dir. */
  to: string;
}

export interface GamePlan {
  id: string;
  dir: string;
  manifest: string;
  helpMd?: string;
  copies: AssetCopy[];
  skip?: string;
}

export interface Plan {
  games: GamePlan[];
  config: Obj;
  warnings: string[];
  remoteUrls: string[];
}

/** One old inline game entry → manifest.yaml text. */
export function toManifest(game: Obj): string {
  const country = game.country;
  const countries = Array.isArray(country)
    ? country.map(String)
    : country === undefined || country === null || country === ''
      ? undefined
      : [String(country)];
  const launcher = isObj(game.launcher) ? game.launcher : {};
  const { type, ...launcherFields } = launcher;

  const head: Obj = {
    title: str(game.title),
    developer: str(game.developer),
    publisher: str(game.publisher),
    players: str(game.players),
    country: countries,
    releaseDate: str(game.releaseDate),
    tags: Array.isArray(game.tags) && game.tags.length > 0 ? game.tags.map(String) : undefined,
    qrUrl: str(game.qrUrl),
    qrLabel: str(game.qrLabel),
  };
  const description = Array.isArray(game.description)
    ? game.description.map(String).filter((p) => p.trim() !== '')
    : typeof game.description === 'string'
      ? game.description.split(/\n\s*\n/).filter((p) => p.trim() !== '')
      : [];

  const lines = ['# Migrated by scripts/migrate-config.ts - format: docs/game-packages.md'];
  lines.push(...emitMapping(head));
  if (description.length > 0) lines.push(...emitParagraphBlock('description', description));
  lines.push('launchers:');
  lines.push(...emitSequence([{ type, ...launcherFields }], 2));
  return `${lines.join('\n')}\n`;
}

export function buildPlan(old: Obj, opts: Options): Plan {
  const configDir = path.dirname(path.resolve(opts.config));
  const gamesDir = path.resolve(opts.gamesDir ?? path.join(configDir, 'games'));
  const assetsDir = path.resolve(opts.assetsDir ?? path.join(configDir, 'games'));
  const warnings: string[] = [];
  const remoteUrls: string[] = [];
  const games = Array.isArray(old.games) ? old.games.filter(isObj) : [];
  const plans: GamePlan[] = [];

  for (const game of games) {
    const id = str(game.id) ?? '';
    if (!isValidGameId(id)) {
      warnings.push(`game '${id}': not a valid package folder name - skipped, rename it first`);
      continue;
    }
    const dir = path.join(gamesDir, id);
    const plan: GamePlan = { id, dir, manifest: toManifest(game), copies: [] };
    const dropped = Object.keys(game).filter((k) => !HANDLED_GAME_KEYS.has(k));
    if (dropped.length > 0) warnings.push(`game '${id}': dropped unsupported keys ${dropped.join(', ')}`);

    if (fs.existsSync(path.join(dir, MANIFEST_FILE)) && !opts.force) {
      plan.skip = `${MANIFEST_FILE} already exists (use --force to overwrite)`;
    }
    if (typeof game.helpMd === 'string' && game.helpMd.trim() !== '') plan.helpMd = game.helpMd;

    const asset = (url: unknown, stem: string) => {
      if (typeof url !== 'string' || url === '') return;
      if (/^https?:\/\//i.test(url)) {
        remoteUrls.push(`${id}: ${stem} ← ${url}`);
        return;
      }
      const rel = legacyAssetPath(url);
      if (rel === null) {
        warnings.push(`game '${id}': unsupported asset URL '${url}' - skipped`);
        return;
      }
      const from = path.join(assetsDir, rel);
      if (!fs.existsSync(from)) {
        warnings.push(`game '${id}': asset '${url}' not found at ${from}`);
        return;
      }
      const ext = path.extname(from).toLowerCase() || '.jpg';
      plan.copies.push({ from, to: `${stem}${ext}` });
    };
    asset(game.coverUrl, 'cover');
    asset(game.backgroundUrl, 'background');
    asset(game.logoUrl, 'logo');
    const shots = Array.isArray(game.screenshotUrls) ? game.screenshotUrls : [];
    let n = 0;
    for (const url of shots) {
      const before = plan.copies.length;
      asset(url, `screenshots/${n + 1}`);
      if (plan.copies.length > before) n++;
    }
    plans.push(plan);
  }

  return { games: plans, config: migrateMainConfig(old, games, warnings), warnings, remoteUrls };
}

/** Everything but `games`, with categories and `ui.languages` converted. */
export function migrateMainConfig(old: Obj, games: Obj[], warnings: string[]): Obj {
  const out: Obj = {};
  const oldCats = Array.isArray(old.categories) ? old.categories.filter(isObj) : [];
  const sorted = oldCats
    .map((c, i) => ({ c, i }))
    .sort((a, b) => (Number(a.c.sortOrder ?? 0) - Number(b.c.sortOrder ?? 0)) || a.i - b.i)
    .map(({ c }) => c);
  const catIds = new Set(sorted.map((c) => str(c.id)));
  for (const g of games) {
    if (!catIds.has(str(g.categoryId))) {
      warnings.push(
        `game '${str(g.id)}': categoryId '${str(g.categoryId)}' matches no category - ` +
          'it is installed but not listed anywhere',
      );
    }
  }
  const categories = sorted.map((c) => ({
    id: str(c.id),
    label: str(c.label) ?? str(c.id) ?? '',
    games: games.filter((g) => str(g.categoryId) === str(c.id)).map((g) => str(g.id)),
  }));

  for (const [key, value] of Object.entries(old)) {
    // An all-commented-out section (`runners:` with nothing under it) parses
    // as null; the launcher treats a missing section the same way.
    if (key === 'games' || value === null) continue;
    if (key === 'categories') {
      out.categories = categories;
      continue;
    }
    if (key === 'ui' && isObj(value) && 'languages' in value) {
      const { languages, ...rest } = value;
      const list = Array.isArray(languages) ? languages.map(String) : [];
      const ui: Obj = {};
      // Keep `language` first so it's easy to spot.
      if (list.length > 0) ui.language = list[0];
      Object.assign(ui, rest);
      if (list.length > 1) {
        warnings.push(
          `ui.languages [${list.join(', ')}] became ui.language: ${list[0]} - the launcher now ` +
            'runs in a single language, change it if needed',
        );
      }
      out.ui = ui;
      continue;
    }
    out[key] = value;
  }
  if (!('categories' in out)) out.categories = categories;
  return out;
}

export function renderMainConfig(cfg: Obj): string {
  const header = [
    '# SideLauncher configuration - migrated by scripts/migrate-config.ts.',
    '# Comments from the previous file were not kept; every option is documented',
    '# in config.yaml.example. Games now live in games/<id>/ packages',
    '# (docs/game-packages.md); categories list them by id.',
    '',
  ];
  const lines: string[] = [];
  for (const [key, value] of Object.entries(cfg)) {
    lines.push(...emitMapping({ [key]: value }));
    lines.push('');
  }
  return `${header.concat(lines).join('\n').trimEnd()}\n`;
}

/** Applies one game's plan. Sources are read before anything is written so a
 * package folder that is also the legacy asset folder can't clobber a file
 * it still has to copy from. */
function applyGame(plan: GamePlan, force: boolean): string[] {
  const notes: string[] = [];
  const buffers = plan.copies.map((c) => ({ ...c, data: fs.readFileSync(c.from) }));
  fs.mkdirSync(plan.dir, { recursive: true });
  for (const c of buffers) {
    const to = path.join(plan.dir, c.to);
    if (path.resolve(c.from) === path.resolve(to)) continue;
    fs.mkdirSync(path.dirname(to), { recursive: true });
    fs.writeFileSync(to, c.data);
  }
  fs.writeFileSync(path.join(plan.dir, MANIFEST_FILE), plan.manifest);
  if (plan.helpMd) {
    const help = path.join(plan.dir, 'help.md');
    if (fs.existsSync(help) && !force) notes.push('help.md exists - kept (use --force)');
    else fs.writeFileSync(help, plan.helpMd.endsWith('\n') ? plan.helpMd : `${plan.helpMd}\n`);
  }
  return notes;
}

function writeMainConfig(opts: Options, text: string): string {
  const src = path.resolve(opts.config);
  const mode = fs.statSync(src).mode & 0o777;
  if (!opts.inPlace) {
    const out = path.join(path.dirname(src), 'config.migrated.yaml');
    fs.writeFileSync(out, text, { mode });
    fs.chmodSync(out, mode);
    return out;
  }
  let backup = `${src}.bak`;
  if (fs.existsSync(backup)) backup = `${src}.${Date.now()}.bak`;
  fs.copyFileSync(src, backup);
  fs.writeFileSync(src, text);
  fs.chmodSync(src, mode);
  console.log(`Backed up the old config to ${backup}`);
  return src;
}

function main() {
  const opts = parseArgs(process.argv.slice(2));
  const old = Bun.YAML.parse(fs.readFileSync(opts.config, 'utf8'));
  if (!isObj(old)) {
    console.error(`${opts.config} is not a YAML mapping`);
    process.exit(1);
  }
  if (!Array.isArray(old.games)) {
    console.error(`${opts.config} has no top-level 'games:' list - nothing to migrate.`);
    process.exit(1);
  }

  const plan = buildPlan(old, opts);
  const configText = renderMainConfig(plan.config);

  for (const g of plan.games) {
    const action = g.skip ? `SKIP (${g.skip})` : `${g.copies.length} asset(s)${g.helpMd ? ' + help.md' : ''}`;
    console.log(`${g.id.padEnd(32)} → ${g.dir}  ${action}`);
  }

  if (opts.dryRun) {
    console.log('\n--- new main config (dry run) ---\n');
    console.log(configText);
  } else {
    for (const g of plan.games.filter((g) => !g.skip)) {
      for (const note of applyGame(g, opts.force)) plan.warnings.push(`game '${g.id}': ${note}`);
    }
    const written = writeMainConfig(opts, configText);
    console.log(`\nWrote main config to ${written}`);

    console.log('\nValidating packages…\n');
    let invalid = 0;
    for (const g of plan.games) {
      const report = validatePackage(g.dir, g.id);
      if (report.errors.length > 0) invalid++;
      console.log(formatReport(report));
    }
    console.log(`\n${plan.games.length - invalid}/${plan.games.length} package(s) valid.`);
  }

  if (plan.warnings.length > 0) {
    console.log('\nWarnings:');
    for (const w of plan.warnings) console.log(`  - ${w}`);
  }
  if (plan.remoteUrls.length > 0) {
    console.log('\nRemote assets were NOT migrated - download them into the package by hand:');
    for (const u of plan.remoteUrls) console.log(`  - ${u}`);
  }
  if (!opts.dryRun) {
    console.log(
      '\nThe old asset files (e.g. screenshot1.jpg) were copied, not moved; delete them once the\n' +
        'launcher shows everything correctly.' +
        (opts.inPlace
          ? ''
          : '\nReview config.migrated.yaml, then replace config.yaml with it (keep the file chmod 600\n' +
            'if it holds an MQTT password).'),
    );
  }
}

if (import.meta.main) main();
