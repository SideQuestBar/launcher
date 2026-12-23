// SPDX-License-Identifier: GPL-3.0-or-later
// Game-package validation.
//
// Mirrors `src-tauri/src/games.rs` (the launcher's loader, which is the
// source of truth): anything the loader rejects is an `error` here, anything
// it logs and skips over is a `warning`. A few extra checks the launcher
// can't afford at boot (missing packaged files, unlabelled launch options,
// executables without their executable bit, help.md images and QR codes that
// won't be shown) are reported as warnings too.
// Keep this file, games.rs and docs/game-packages.md in sync.

import fs from 'node:fs';
import path from 'node:path';
import countries from '../../../src/i18n/countries-en';
import { HELP_IMAGE_EXTENSIONS, packageImagePath } from '../../../src/lib/packagePath';
import { fitsQrCode } from '../../../src/lib/qrLink';
import { saveFolderProblem, saveMatcher, saveRulesProblems } from './saveRules';
import { paint } from './ui';
import { parseYaml, readUtf8 } from './yaml-read';

export const MANIFEST_FILE = 'manifest.yaml';
export const HELP_FILE = 'help.md';
/** The most the launcher reads of each of the two. */
const MAX_TEXT_BYTES = 1024 * 1024;

/** Accepted image extensions, in lookup preference order. */
export const IMAGE_EXTENSIONS = ['jpg', 'jpeg', 'png', 'webp'] as const;

export const CONTROLLER_LAYOUT_KEYS = [
  'a',
  'b',
  'x',
  'y',
  'lb',
  'rb',
  'lt',
  'rt',
  'leftStick',
  'rightStick',
  'leftStickPress',
  'rightStickPress',
  'dpad',
  'dpadUp',
  'dpadDown',
  'dpadLeft',
  'dpadRight',
  'view',
  'menu',
] as const;

export const CONTROLLER_LAYOUT_ALIASES: Record<string, string> = {
  start: 'menu',
  select: 'view',
  back: 'view',
  l3: 'leftStickPress',
  r3: 'rightStickPress',
};

export const MANIFEST_KEYS = [
  'title',
  'developer',
  'publisher',
  'players',
  'country',
  'releaseDate',
  'tags',
  'qrUrl',
  'qrLabel',
  'description',
  'launchers',
  'launcher',
  'controllerLayout',
  'saves',
] as const;

export const LAUNCHER_TYPES = ['executable', 'steam', 'pcsx2', 'duckstation', 'proton'] as const;
export type LauncherType = (typeof LAUNCHER_TYPES)[number];

/**
 * Not a launcher of its own: starts the game's first `pcsx2` / `duckstation`
 * option on one of the signed-in player's memory-card slots.
 */
export const PERSONAL_SAVE_TYPE = 'personal-save';

/** A launch option's `leaderboard`: the platform's id (the launcher's `is_leaderboard_id`). */
const LEADERBOARD_ID = /^[A-Za-z0-9-]{1,64}$/;

/**
 * A launch option's `id`, what categories name it by: lower-case letters and
 * digits, words joined by single dashes, at most 40 characters. Mirror of the
 * launcher's `is_launch_option_id` and the platform's `isLaunchOptionId`.
 */
export function isLaunchOptionId(id: unknown): id is string {
  return typeof id === 'string' && id.length <= 40 && /^[a-z0-9]+(?:-[a-z0-9]+)*$/.test(id);
}

/** A launch option's `signIn` (the launcher's `SignIn`). */
export const SIGN_IN_CHOICES = ['required', 'suggested', 'optional'];

/** Fields each launcher `type` understands (besides `type`, `label`, `description`). */
export const LAUNCHER_FIELDS: Record<LauncherType, { required: string[]; optional: string[] }> = {
  executable: { required: ['path'], optional: ['args', 'workingDir'] },
  steam: { required: ['appId'], optional: ['args'] },
  pcsx2: { required: ['isoPath'], optional: ['extraArgs', 'memoryCards'] },
  duckstation: { required: ['isoPath'], optional: ['extraArgs', 'memoryCards'] },
  proton: { required: ['exe'], optional: ['prefix', 'extraEnv', 'extraArgs'] },
};

export function isLauncherType(v: unknown): v is LauncherType {
  return typeof v === 'string' && (LAUNCHER_TYPES as readonly string[]).includes(v);
}

/**
 * Mirrors `package_relative` in games.rs: launch paths (`path`, `isoPath`,
 * `exe`, `workingDir`) must stay inside the package folder.
 */
export function isPackageRelative(p: string): boolean {
  return (
    p.trim() !== '' &&
    !p.includes('\0') &&
    !p.startsWith('~') &&
    !p.startsWith('/') &&
    !p.split('/').includes('..')
  );
}

/** Whether `full` (an existing path) resolves inside `dir`, following symlinks. */
function resolvesInside(dir: string, full: string): boolean {
  const real = fs.realpathSync(full);
  const base = fs.realpathSync(dir);
  return real === base || real.startsWith(base + path.sep);
}

/** Mirrors `read_text` in games.rs. */
function readText(dir: string, name: string): string {
  const full = path.join(dir, name);
  if (!resolvesInside(dir, full)) throw new Error('it resolves outside the package folder');
  const stat = fs.statSync(full);
  if (!stat.isFile()) throw new Error('not a regular file');
  if (stat.size > MAX_TEXT_BYTES) throw new Error(`larger than ${MAX_TEXT_BYTES / 1024} KiB`);
  return readUtf8(full);
}

/**
 * Mirrors yaml_size.rs: whether a manifest with its aliases written out is
 * more than the launcher reads. An alias is the same object here, and can
 * contain itself.
 */
function isTooLargeWrittenOut(manifest: unknown): boolean {
  let bytes = 0;
  const todo = [manifest];
  while (todo.length > 0) {
    const value = todo.pop();
    bytes += 1 + (typeof value === 'string' ? Buffer.byteLength(value) : 0);
    if (bytes > MAX_TEXT_BYTES) return true;
    if (Array.isArray(value)) for (const item of value) todo.push(item);
    else if (isPlainObject(value))
      for (const [key, item] of Object.entries(value)) todo.push(key, item);
  }
  return false;
}

/**
 * `<dir>/<rel>`, if the package has it under exactly that name. Windows and
 * macOS also find `bin\Game.exe` or `Bin/game.exe`, the stations don't.
 */
function findInPackage(dir: string, rel: string): string | undefined {
  let at = dir;
  for (const name of rel.split('/').filter((s) => s !== '' && s !== '.')) {
    try {
      if (!fs.readdirSync(at).includes(name)) return undefined;
    } catch {
      return undefined;
    }
    at = path.join(at, name);
  }
  return fs.existsSync(at) ? at : undefined;
}

/** Image references in help.md: `![alt](src)` and raw-HTML `<img src>`. */
export function helpImageRefs(md: string): string[] {
  const refs: string[] = [];
  for (const m of md.matchAll(/!\[[^\]]*\]\(\s*(?:<([^>]*)>|([^\s)]+))/g)) {
    refs.push(m[1] ?? m[2]);
  }
  for (const m of md.matchAll(/<img\b[^>]*?\bsrc\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))/gi)) {
    refs.push(m[1] ?? m[2] ?? m[3]);
  }
  return refs;
}

export function isValidGameId(id: string): boolean {
  return id.length <= 64 && /^[A-Za-z0-9][A-Za-z0-9._-]*$/.test(id);
}

/** The launcher's country table: ISO 3166-1 alpha-2 plus ENG / SCT / WAL. */
export function isKnownCountry(code: string): boolean {
  return Object.hasOwn(countries, code.trim().toUpperCase());
}

export function canonicalControllerKey(key: string): string | undefined {
  const lower = key.toLowerCase();
  const alias = Object.entries(CONTROLLER_LAYOUT_ALIASES).find(([a]) => a === lower);
  if (alias) return alias[1];
  return CONTROLLER_LAYOUT_KEYS.find((k) => k.toLowerCase() === lower);
}

/**
 * Regular files in `dir` by their exact names. Artwork, help.md and the
 * screenshots/ and launch/ folders are found by their lower-case names only,
 * as on the launcher (`list_files` in games.rs) and the platform: the
 * stations run on case-sensitive Linux filesystems.
 */
function listFiles(dir: string): Set<string> {
  const out = new Set<string>();
  let entries: fs.Dirent[];
  try {
    entries = fs.readdirSync(dir, { withFileTypes: true });
  } catch {
    return out;
  }
  for (const e of entries) {
    if (e.isFile() || e.isSymbolicLink()) out.add(e.name);
  }
  return out;
}

export function findImage(dir: string, stem: string): string | undefined {
  const files = listFiles(dir);
  for (const ext of IMAGE_EXTENSIONS) {
    if (files.has(`${stem}.${ext}`)) return `${stem}.${ext}`;
  }
  return undefined;
}

/** Entries that only differ by case from a name the launcher looks for. */
function miscasedNames(dir: string): string[] {
  let entries: fs.Dirent[];
  try {
    entries = fs.readdirSync(dir, { withFileTypes: true });
  } catch {
    return [];
  }
  const artwork = /^(cover|background|logo)\.(jpg|jpeg|png|webp)$/;
  return entries
    .filter((e) => {
      const lower = e.name.toLowerCase();
      if (lower === e.name) return false;
      return e.isDirectory()
        ? lower === 'screenshots' || lower === 'launch'
        : artwork.test(lower) || lower === HELP_FILE;
    })
    .map((e) => e.name)
    .sort();
}

/** `<n>.<ext>` images in `dir`, sorted numerically; other files are ignored. */
export function numberedImages(dir: string): Map<number, string> {
  const found = new Map<number, string>();
  const rank = (name: string) =>
    IMAGE_EXTENSIONS.indexOf(
      name.slice(name.lastIndexOf('.') + 1).toLowerCase() as (typeof IMAGE_EXTENSIONS)[number],
    );
  for (const name of listFiles(dir)) {
    const m = /^(\d+)\.([a-z]+)$/.exec(name);
    if (!m || !(IMAGE_EXTENSIONS as readonly string[]).includes(m[2])) continue;
    const n = Number.parseInt(m[1], 10);
    if (!Number.isSafeInteger(n) || n > 0xffffffff) continue;
    const prev = found.get(n);
    if (prev === undefined || rank(name) < rank(prev)) found.set(n, name);
  }
  return new Map([...found.entries()].sort((a, b) => a[0] - b[0]));
}

export interface PackageInventory {
  cover?: string;
  background?: string;
  logo?: string;
  screenshots: string[];
  /** One entry per launch option: the `launch/<n>` file, if any. */
  launchImages: (string | undefined)[];
  launchOptions: { label?: string; type: string }[];
  helpMd: boolean;
  controllerKeys: string[];
  /** Where the game keeps players' progress (`saves.folder`). */
  saveFolder?: string;
}

export interface PackageReport {
  id: string;
  dir: string;
  /** Problems that make the launcher skip the package. */
  errors: string[];
  /** Problems the launcher tolerates (and logs). */
  warnings: string[];
  inventory: PackageInventory;
}

const NO_VALUE = 'has no value - remove it or give it one';

const isPlainObject = (v: unknown): v is Record<string, unknown> =>
  typeof v === 'object' && v !== null && !Array.isArray(v);

const isStringList = (v: unknown): v is string[] =>
  Array.isArray(v) && v.every((x) => typeof x === 'string');

/**
 * Validates `dir` as a game package with id `id` (defaults to the folder
 * name). Never throws for package problems - they land in `errors`.
 */
export function validatePackage(dir: string, id: string = path.basename(dir)): PackageReport {
  const report: PackageReport = {
    id,
    dir,
    errors: [],
    warnings: [],
    inventory: {
      screenshots: [],
      launchImages: [],
      launchOptions: [],
      helpMd: false,
      controllerKeys: [],
    },
  };
  const { errors, warnings, inventory } = report;

  if (!isValidGameId(id)) {
    errors.push(
      `invalid game id '${id}' - ids may only contain letters, digits, '-', '_' and '.', ` +
        'must start with a letter or digit and be at most 64 characters',
    );
  }

  let raw: string;
  try {
    raw = readText(dir, MANIFEST_FILE);
  } catch (err) {
    errors.push(`cannot read ${MANIFEST_FILE}: ${(err as Error).message}`);
    return report;
  }

  let manifest: unknown;
  try {
    const yaml = parseYaml(raw, MANIFEST_FILE);
    manifest = yaml.value;
    errors.push(...yaml.problems);
  } catch (err) {
    errors.push(`${MANIFEST_FILE} is not valid YAML: ${(err as Error).message}`);
    return report;
  }
  if (isTooLargeWrittenOut(manifest)) {
    errors.push(`${MANIFEST_FILE} is too large with its aliases written out`);
    return report;
  }
  if (!isPlainObject(manifest)) {
    errors.push(`${MANIFEST_FILE} must be a mapping of fields (title, developer, ...)`);
    return report;
  }

  for (const key of Object.keys(manifest)) {
    if (!(MANIFEST_KEYS as readonly string[]).includes(key)) {
      warnings.push(`unknown manifest key '${key}' (ignored)`);
    }
  }

  const requireString = (key: string) => {
    const v = manifest[key];
    if (v === undefined || v === null) errors.push(`missing required field '${key}'`);
    else if (typeof v !== 'string') errors.push(`'${key}' must be a string`);
  };
  const requireScalar = (key: string) => {
    const v = manifest[key];
    if (v === undefined || v === null) errors.push(`missing required field '${key}'`);
    else if (typeof v !== 'string' && typeof v !== 'number')
      errors.push(`'${key}' must be a string or a number`);
  };
  const optionalString = (key: string) => {
    const v = manifest[key];
    if (v !== undefined && v !== null && typeof v !== 'string')
      errors.push(`'${key}' must be a string`);
  };

  requireString('title');
  requireString('developer');
  optionalString('publisher');
  requireScalar('players');
  requireScalar('releaseDate');
  optionalString('qrUrl');
  if (typeof manifest.qrUrl === 'string' && !fitsQrCode(manifest.qrUrl))
    warnings.push("'qrUrl' is too long for a QR code (at most 2,953 bytes) - it isn't shown");
  optionalString('qrLabel');

  // Most optional fields may be left blank, but not this one (nor the ones
  // `validateLaunchOption` says so about).
  const country = manifest.country;
  if (country === null) errors.push(`'country' ${NO_VALUE}`);
  else if (country !== undefined) {
    const codes = typeof country === 'string' ? [country] : country;
    if (!isStringList(codes)) {
      errors.push("'country' must be a string or a list of strings");
    } else {
      for (const c of codes) {
        if (!isKnownCountry(c))
          warnings.push(
            `country '${c}' is not a known country code (ISO 3166-1 alpha-2 such as GB, or ENG/SCT/WAL) - shown as plain text`,
          );
      }
    }
  }

  const tags = manifest.tags;
  if (tags !== undefined && tags !== null && !isStringList(tags)) {
    errors.push("'tags' must be a list of strings");
  }

  const description = manifest.description;
  if (
    description !== undefined &&
    description !== null &&
    typeof description !== 'string' &&
    !isStringList(description)
  ) {
    errors.push("'description' must be a text block or a list of paragraphs");
  }

  // ---- launchers ---------------------------------------------------------
  if ('launchers' in manifest && 'launcher' in manifest) {
    errors.push("use either 'launchers' or 'launcher', not both");
  }
  const launchers = manifest.launchers ?? manifest.launcher;
  let optionCount = 0;
  if (launchers === undefined || launchers === null) {
    errors.push("missing required field 'launchers'");
  } else if (!Array.isArray(launchers)) {
    errors.push("'launchers' must be a list (start each entry with '- ')");
  } else if (launchers.length === 0) {
    errors.push("'launchers' must define at least one entry");
  } else {
    optionCount = launchers.length;
    const ids = new Set<string>();
    for (const [i, opt] of launchers.entries()) {
      validateLaunchOption(opt, i, launchers.length, dir, report, ids);
    }
    validatePersonalSave(launchers, errors, warnings);
  }

  // ---- saved progress ----------------------------------------------------
  const saveRules = validateSaves(manifest.saves, launchers, report);
  validateSaveStarts(launchers, saveRules, report);

  // ---- controller layout -------------------------------------------------
  const layout = manifest.controllerLayout;
  if (layout !== undefined && layout !== null) {
    if (!isPlainObject(layout)) {
      errors.push("'controllerLayout' must map button names to labels");
    } else {
      for (const [key, label] of Object.entries(layout)) {
        if (typeof label !== 'string') {
          errors.push(`controllerLayout '${key}' must be a text label`);
          continue;
        }
        const canonical = canonicalControllerKey(key);
        if (!canonical) warnings.push(`unknown controllerLayout key '${key}' (ignored)`);
        else if (label.trim() !== '' && !inventory.controllerKeys.includes(canonical))
          inventory.controllerKeys.push(canonical);
      }
    }
  }

  // ---- assets -------------------------------------------------------------
  for (const name of miscasedNames(dir)) {
    warnings.push(
      `'${name}' is not used: the launcher only looks for '${name.toLowerCase()}' (lower-case)`,
    );
  }
  inventory.cover = findImage(dir, 'cover');
  inventory.background = findImage(dir, 'background');
  inventory.logo = findImage(dir, 'logo');
  if (!inventory.cover) {
    warnings.push('no cover image (cover.jpg) - the carousel will show a placeholder');
  }
  inventory.screenshots = [...numberedImages(path.join(dir, 'screenshots')).values()];

  const launchImages = numberedImages(path.join(dir, 'launch'));
  for (const n of launchImages.keys()) {
    if (n === 0 || n > optionCount) {
      warnings.push(
        `launch/${launchImages.get(n)} does not match any launch option (there are ${optionCount})`,
      );
    }
  }
  inventory.launchImages = Array.from({ length: optionCount }, (_, i) => launchImages.get(i + 1));
  if (optionCount > 1) {
    inventory.launchImages.forEach((img, i) => {
      if (!img) warnings.push(`launch option ${i + 1} has no image (launch/${i + 1}.jpg)`);
    });
  }

  const helpName = listFiles(dir).has(HELP_FILE) ? HELP_FILE : undefined;
  if (helpName) {
    try {
      const md = readText(dir, helpName);
      inventory.helpMd = md.trim() !== '';
      if (!inventory.helpMd) warnings.push(`${HELP_FILE} is empty (ignored)`);
      else checkHelpImages(md, dir, warnings);
    } catch (err) {
      warnings.push(`cannot read ${HELP_FILE}: ${(err as Error).message}`);
    }
  }

  return report;
}

/** Warns about help.md images the launcher won't display. */
function checkHelpImages(md: string, dir: string, warnings: string[]) {
  for (const ref of helpImageRefs(md)) {
    const segments = packageImagePath(ref);
    if (!segments) {
      warnings.push(
        `${HELP_FILE}: image '${ref}' is not shown - images must be ` +
          `${HELP_IMAGE_EXTENSIONS.join('/')} files inside the package, written relative to it ` +
          '(e.g. map.png or help/map.png)',
      );
      continue;
    }
    const full = findInPackage(dir, segments.join('/'));
    if (!full) {
      warnings.push(`${HELP_FILE}: image '${ref}' not found inside the package`);
    } else if (!resolvesInside(dir, full)) {
      warnings.push(`${HELP_FILE}: image '${ref}' resolves outside the package folder`);
    }
  }
}

function validateLaunchOption(
  opt: unknown,
  i: number,
  total: number,
  dir: string,
  report: PackageReport,
  ids: Set<string>,
) {
  const { errors, warnings, inventory } = report;
  const where = `launchers[${i + 1}]`;
  if (!isPlainObject(opt)) {
    errors.push(`${where} must be a mapping with at least a 'type'`);
    return;
  }
  const type = opt.type;
  const label = typeof opt.label === 'string' ? opt.label : undefined;
  inventory.launchOptions.push({ label, type: typeof type === 'string' ? type : '?' });

  for (const key of ['label', 'description', 'save', 'preset']) {
    if (opt[key] !== undefined && opt[key] !== null && typeof opt[key] !== 'string')
      errors.push(`${where}.${key} must be a string`);
  }
  if (total > 1) {
    // The launcher has names of its own for these.
    const named = SAVE_STARTS.includes(String(opt.save));
    if (!label?.trim() && !named)
      warnings.push(`${where} has no 'label' - shown as "Option ${i + 1}"`);
    if (!named && (typeof opt.description !== 'string' || !opt.description.trim()))
      warnings.push(`${where} has no 'description'`);
  }

  // games.rs `launch_option_id`: a malformed or repeated one is ignored.
  const id = opt.id;
  if (id !== undefined && id !== null) {
    if (!isLaunchOptionId(id))
      warnings.push(
        `${where}.id must be lower-case letters and digits, words joined by '-', at most 40 characters - ignored`,
      );
    else if (ids.has(id))
      warnings.push(`${where}.id '${id}' is already used by another launch option - ignored`);
    else ids.add(id);
  }

  // The launcher ignores a malformed id (games.rs `leaderboard_id`).
  const leaderboard = opt.leaderboard;
  if (
    leaderboard !== undefined &&
    leaderboard !== null &&
    !(typeof leaderboard === 'string' && LEADERBOARD_ID.test(leaderboard.trim()))
  )
    warnings.push(
      `${where}.leaderboard must be a leaderboard id from the SideQuest platform (letters, digits and '-') - ignored`,
    );

  // games.rs `sign_in_choice` / `resolve_sign_in`.
  const signIn = typeof opt.signIn === 'string' ? opt.signIn.trim() : opt.signIn;
  if (signIn !== undefined && signIn !== null && signIn !== '') {
    if (typeof signIn !== 'string' || !SIGN_IN_CHOICES.includes(signIn))
      warnings.push(`${where}.signIn must be one of ${SIGN_IN_CHOICES.join(', ')} - ignored`);
    else if (signIn === 'optional' && typeof leaderboard === 'string' && leaderboard.trim())
      warnings.push(
        `${where}: 'signIn: optional' doesn't go with a 'leaderboard' - guests are asked to sign in`,
      );
  }

  const restartable = opt.restartable;
  if (restartable !== undefined && restartable !== null && typeof restartable !== 'boolean')
    warnings.push(`${where}.restartable must be true or false - ignored`);

  if (type === PERSONAL_SAVE_TYPE) {
    const used = ['type', 'id', 'label', 'description', 'leaderboard', 'signIn', 'restartable'];
    for (const key of Object.keys(opt)) {
      if (!used.includes(key)) warnings.push(`${where}: '${key}' is not used by type '${type}'`);
    }
    return;
  }
  if (!isLauncherType(type)) {
    errors.push(
      `${where}.type must be one of ${[...LAUNCHER_TYPES, PERSONAL_SAVE_TYPE].join(', ')} (got ${JSON.stringify(type)})`,
    );
    return;
  }
  const spec = LAUNCHER_FIELDS[type];
  const known = new Set([
    'type',
    'id',
    'label',
    'description',
    'save',
    'preset',
    'keepProgress',
    'leaderboard',
    'signIn',
    'restartable',
    ...spec.required,
    ...spec.optional,
  ]);
  for (const key of Object.keys(opt)) {
    if (!known.has(key)) warnings.push(`${where}: '${key}' is not used by type '${type}'`);
  }
  for (const key of spec.required) {
    if (opt[key] === undefined || opt[key] === null)
      errors.push(`${where} (${type}) needs '${key}'`);
  }

  for (const key of ['path', 'isoPath', 'exe', 'workingDir', 'prefix', 'memoryCards']) {
    if (key in opt && opt[key] !== null && typeof opt[key] !== 'string')
      errors.push(`${where}.${key} must be a string`);
  }
  for (const key of ['args', 'extraArgs']) {
    if (key in opt && opt[key] !== null && !isStringList(opt[key]))
      errors.push(`${where}.${key} must be a list of strings`);
  }
  for (const key of ['args', 'extraEnv']) {
    if (known.has(key) && opt[key] === null) errors.push(`${where}.${key} ${NO_VALUE}`);
  }
  if (type === 'steam' && 'appId' in opt) {
    const id = opt.appId;
    if (typeof id !== 'number' || !Number.isInteger(id) || id < 0 || id >= 2 ** 64)
      errors.push(`${where}.appId must be a positive whole number`);
  }
  if (type === 'proton' && opt.extraEnv !== undefined && opt.extraEnv !== null) {
    if (
      !isPlainObject(opt.extraEnv) ||
      !Object.values(opt.extraEnv).every((v) => typeof v === 'string')
    )
      errors.push(`${where}.extraEnv must map variable names to string values`);
  }

  for (const key of ['path', 'isoPath', 'exe', 'workingDir', 'memoryCards', 'preset']) {
    const value = opt[key];
    if (!known.has(key) || typeof value !== 'string') continue;
    // A blank `preset` is none.
    if (key === 'preset' && value.trim() === '') continue;
    if (!isPackageRelative(value))
      errors.push(
        `${where}: '${key}: ${value}' must be a path inside the package folder ` +
          "(e.g. game.iso or bin/game.x86_64) - absolute paths, '~' and '..' are not allowed",
      );
  }

  // These name a folder of the package, never the package itself. The
  // launcher also reads `\` in `preset` as `/`, like the platform.
  const presets = {
    memoryCards: typeof opt.memoryCards === 'string' ? opt.memoryCards : '',
    preset: typeof opt.preset === 'string' ? opt.preset.replaceAll('\\', '/') : '',
  };
  for (const [key, folder] of Object.entries(presets)) {
    if (!known.has(key) || !isPackageRelative(String(opt[key] ?? ''))) continue;
    if (!isPackageRelative(folder) || folder.split('/').every((s) => s === '' || s === '.'))
      errors.push(
        `${where}: '${key}: ${opt[key]}' must be a folder inside the package, not the package itself`,
      );
  }

  // Files the package is expected to ship: warn if they aren't there, and
  // refuse a symlink that leads out of the package (the launcher does).
  const shipped = (rel: unknown, what: string): string | undefined => {
    if (typeof rel !== 'string' || !isPackageRelative(rel)) return undefined;
    const full = findInPackage(dir, rel);
    if (!full) {
      const other = fs.existsSync(path.join(dir, rel));
      const hint = rel.includes('\\')
        ? " - write '/' between folders"
        : other
          ? ' - upper and lower case must match'
          : '';
      if (what !== 'workingDir')
        warnings.push(`${where}: ${what} '${rel}' not found inside the package${hint}`);
      return undefined;
    }
    if (!resolvesInside(dir, full)) {
      errors.push(`${where}: ${what} '${rel}' resolves outside the package folder`);
      return undefined;
    }
    return full;
  };
  if (type === 'executable' && typeof opt.path === 'string') {
    // A bare name (`love`, `python3`) is looked up on PATH unless the
    // package ships a file by that name.
    if (/[\\/]/.test(opt.path) || fs.existsSync(path.join(dir, opt.path))) {
      const full = shipped(opt.path, 'path');
      if (full && process.platform !== 'win32' && !isExecutable(full))
        warnings.push(
          `${where}: '${opt.path}' is not executable - run chmod +x on it before packing`,
        );
    }
    shipped(opt.workingDir, 'workingDir');
  }
  if (type === 'pcsx2' || type === 'duckstation') {
    shipped(opt.isoPath, 'isoPath');
    const cards = shipped(opt.memoryCards, 'memoryCards');
    if (cards && !hasMemoryCards(cards))
      warnings.push(
        `${where}: memoryCards '${opt.memoryCards}' holds no memory-card files - the launcher refuses to start this option`,
      );
  }
  if (type === 'proton') shipped(opt.exe, 'exe');
}

/** Mirrors `copy_cards` in memory_cards/mod.rs: plain, visible files only. */
function hasMemoryCards(folder: string): boolean {
  try {
    return fs
      .readdirSync(folder, { withFileTypes: true })
      .some((e) => e.isFile() && !e.name.startsWith('.'));
  } catch {
    return false;
  }
}

/**
 * `save` of a launch option; `preset` is the fourth way to start, and with
 * `keepProgress: true` the game's common save of that preset (one for
 * everybody, kept for the next player).
 */
const SAVE_STARTS = ['own', 'new', 'shared'];

/** Mirrors `save_start` in games.rs, and looks into the presets. */
function validateSaveStarts(launchers: unknown, rules: string[] | null, report: PackageReport) {
  if (!Array.isArray(launchers)) return;
  for (const [i, opt] of launchers.entries()) {
    if (!isPlainObject(opt) || opt.type === PERSONAL_SAVE_TYPE) continue;
    const preset = typeof opt.preset === 'string' && opt.preset.trim() ? opt.preset : null;
    const save = typeof opt.save === 'string' && opt.save.trim() ? opt.save.trim() : null;
    const warn = (text: string) => report.warnings.push(`launchers[${i + 1}]: ${text}`);
    const folder =
      preset && isPackageRelative(preset) ? findInPackage(report.dir, preset) : undefined;
    if (folder && !resolvesInside(report.dir, folder)) {
      report.errors.push(
        `launchers[${i + 1}]: preset '${preset}' resolves outside the package folder`,
      );
      continue;
    }
    const keep = opt.keepProgress;
    if (keep !== undefined && keep !== null && typeof keep !== 'boolean')
      warn("'keepProgress' must be true or false - ignored");
    else if (keep === true && !preset) warn("'keepProgress' is ignored without 'preset'");
    if (!preset && !save) continue;
    if (save && !SAVE_STARTS.includes(save))
      warn(`unknown 'save: ${save}' (${SAVE_STARTS.join(', ')}) - ignored`);
    if (save && preset) warn("'save' is ignored next to 'preset'");
    if (!rules) warn("'save' / 'preset' is ignored: the game has no usable 'saves'");
    else if (opt.memoryCards) warn("'save' / 'preset' is ignored: the option has 'memoryCards'");
    else if (preset && isPackageRelative(preset)) {
      const files = folder ? listTree(folder) : [];
      if (!files.some(saveMatcher(rules)))
        warn(
          `preset '${preset}' holds no file the save rules include - the launcher refuses to start it`,
        );
    }
  }
}

/**
 * The files below `dir`, without following links, like `list_tree` in
 * save_files.rs. A recursive `readdir` does follow them: a few that lead back
 * up have it go round until the memory is full.
 */
function listTree(dir: string, prefix = ''): string[] {
  let entries: fs.Dirent[];
  try {
    entries = fs.readdirSync(dir, { withFileTypes: true });
  } catch {
    return [];
  }
  return entries.flatMap((e) => {
    if (e.isDirectory()) return listTree(path.join(dir, e.name), `${prefix}${e.name}/`);
    return e.isFile() ? [prefix + e.name] : [];
  });
}

/**
 * Mirrors `save_rules` in games.rs: whatever is wrong with `saves`, the game
 * still loads, but keeps nobody's progress.
 */
function validateSaves(saves: unknown, launchers: unknown, report: PackageReport): string[] | null {
  if (saves === undefined || saves === null) return null;
  let rules: string[] = [];
  const problems: string[] = [];
  if (!isPlainObject(saves) || typeof saves.folder !== 'string') {
    problems.push("needs a 'folder' and a list of 'files'");
  } else {
    const folder = saveFolderProblem(saves.folder);
    if (folder) problems.push(`folder '${saves.folder}' ${folder}`);
    const files = typeof saves.files === 'string' ? saves.files.split('\n') : saves.files;
    if (!isStringList(files)) problems.push("'files' must be a list of rules");
    else {
      rules = files;
      problems.push(...saveRulesProblems(files));
    }
    const options = Array.isArray(launchers) ? launchers.filter(isPlainObject) : [];
    if (options.some((o) => o.type === PERSONAL_SAVE_TYPE))
      problems.push(`can't be combined with a '${PERSONAL_SAVE_TYPE}' launch option`);
    const only = saves.folder.startsWith('{memoryCards}')
      ? ['pcsx2', 'duckstation']
      : saves.folder.startsWith('{prefix}')
        ? ['proton', 'steam']
        : null;
    if (only && !options.some((o) => only.includes(String(o.type))))
      problems.push(`'${saves.folder}' needs a ${only.join(' or ')} launch option`);
  }
  for (const p of problems) report.warnings.push(`saves: ${p} - players' progress is not kept`);
  if (problems.length || !isPlainObject(saves)) return null;
  report.inventory.saveFolder = String(saves.folder);
  return rules;
}

/** Mirrors the personal-save resolution in games.rs `load_game`. */
function validatePersonalSave(launchers: unknown[], errors: string[], warnings: string[]) {
  const typeOf = (o: unknown) => (isPlainObject(o) ? o.type : undefined);
  const personal = launchers.flatMap((o, i) => (typeOf(o) === PERSONAL_SAVE_TYPE ? [i + 1] : []));
  if (personal.length === 0) return;
  for (const n of personal.slice(1))
    warnings.push(`launchers[${n}]: only one '${PERSONAL_SAVE_TYPE}' option is used - ignored`);
  const emulator = launchers.some((o) => typeOf(o) === 'pcsx2' || typeOf(o) === 'duckstation');
  if (!emulator) {
    warnings.push(
      `launchers[${personal[0]}]: '${PERSONAL_SAVE_TYPE}' needs a 'pcsx2' or 'duckstation' option to start - ignored`,
    );
    if (personal.length === launchers.length)
      errors.push("'launchers' must define at least one entry besides personal-save");
  }
}

function isExecutable(file: string): boolean {
  try {
    const st = fs.statSync(file);
    return st.isDirectory() || (st.mode & 0o111) !== 0;
  } catch {
    return true;
  }
}

/** Multi-line human summary of a report. */
export function formatReport(report: PackageReport): string {
  const { inventory: inv } = report;
  const lines: string[] = [];
  const status = report.errors.length > 0 ? paint('INVALID', 'red') : paint('OK', 'green');
  lines.push(`${status}  ${report.id}  ${paint(`(${report.dir})`, 'dim')}`);
  lines.push(`  cover:        ${inv.cover ?? '-'}`);
  lines.push(`  background:   ${inv.background ?? '-'}`);
  lines.push(`  logo:         ${inv.logo ?? '-'}`);
  lines.push(`  screenshots:  ${inv.screenshots.length}`);
  inv.launchOptions.forEach((opt, i) => {
    const img = inv.launchImages[i] ? `launch/${inv.launchImages[i]}` : 'no image';
    lines.push(`  launch ${i + 1}:     ${opt.label ?? '(no label)'} [${opt.type}] - ${img}`);
  });
  lines.push(`  help.md:      ${inv.helpMd ? 'yes' : '-'}`);
  lines.push(
    `  controls:     ${inv.controllerKeys.length > 0 ? inv.controllerKeys.join(', ') : '-'}`,
  );
  lines.push(`  saves:        ${inv.saveFolder ?? '-'}`);
  for (const e of report.errors) lines.push(`  ${paint('error:', 'red')}   ${e}`);
  for (const w of report.warnings) lines.push(`  ${paint('warning:', 'yellow')} ${w}`);
  return lines.join('\n');
}
