// SPDX-License-Identifier: GPL-3.0-or-later
// Game-package validation shared by `import-game.ts`, `migrate-config.ts`
// and `add-steam-game.ts`.
//
// Mirrors `src-tauri/src/games.rs` (the launcher's loader, which is the
// source of truth): anything the loader rejects is an `error` here, anything
// it logs and skips over is a `warning`. A few extra checks the launcher
// can't afford at boot (missing packaged files, unlabelled launch options)
// are reported as warnings too. Keep this file, games.rs and
// docs/game-packages.md in sync.

import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

export const MANIFEST_FILE = 'manifest.yaml';
export const HELP_FILE = 'help.md';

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
] as const;

/** Fields each launcher `type` understands (besides `type`, `label`, `description`). */
export const LAUNCHER_FIELDS: Record<string, { required: string[]; optional: string[] }> = {
  executable: { required: ['path'], optional: ['args', 'workingDir'] },
  steam: { required: ['appId'], optional: [] },
  pcsx2: { required: ['isoPath'], optional: ['extraArgs'] },
  duckstation: { required: ['isoPath'], optional: ['extraArgs'] },
  proton: { required: ['exe'], optional: ['prefix', 'extraEnv', 'extraArgs'] },
};

export function isValidGameId(id: string): boolean {
  return id.length <= 64 && /^[A-Za-z0-9][A-Za-z0-9._-]*$/.test(id);
}

/** `"Retro Classics!"` → `retro-classics`. Same rule as the launcher. */
export function slugify(label: string): string {
  let out = '';
  for (const c of label.toLowerCase()) {
    if (/[\p{L}\p{N}]/u.test(c)) out += c;
    else if (out.length > 0 && !out.endsWith('-')) out += '-';
  }
  return out.replace(/-+$/, '');
}

export function canonicalControllerKey(key: string): string | undefined {
  const lower = key.toLowerCase();
  const alias = Object.entries(CONTROLLER_LAYOUT_ALIASES).find(([a]) => a === lower);
  if (alias) return alias[1];
  return CONTROLLER_LAYOUT_KEYS.find((k) => k.toLowerCase() === lower);
}

/** Directory entries keyed by lower-cased name (so `Cover.JPG` is the cover). */
function listFiles(dir: string): Map<string, string> {
  const out = new Map<string, string>();
  let entries: fs.Dirent[];
  try {
    entries = fs.readdirSync(dir, { withFileTypes: true });
  } catch {
    return out;
  }
  for (const e of entries) {
    if (e.isFile() || e.isSymbolicLink()) out.set(e.name.toLowerCase(), e.name);
  }
  return out;
}

export function findImage(dir: string, stem: string): string | undefined {
  const files = listFiles(dir);
  for (const ext of IMAGE_EXTENSIONS) {
    const name = files.get(`${stem}.${ext}`);
    if (name) return name;
  }
  return undefined;
}

/** `<n>.<ext>` images in `dir`, sorted numerically; other files are ignored. */
export function numberedImages(dir: string): Map<number, string> {
  const found = new Map<number, string>();
  const rank = (name: string) =>
    IMAGE_EXTENSIONS.indexOf(
      name.slice(name.lastIndexOf('.') + 1).toLowerCase() as (typeof IMAGE_EXTENSIONS)[number],
    );
  for (const [lower, name] of listFiles(dir)) {
    const m = /^(\d+)\.([a-z]+)$/.exec(lower);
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

const isPlainObject = (v: unknown): v is Record<string, unknown> =>
  typeof v === 'object' && v !== null && !Array.isArray(v);

const isStringList = (v: unknown): v is string[] =>
  Array.isArray(v) && v.every((x) => typeof x === 'string');

function expandTilde(p: string): string {
  return p.startsWith('~/') ? path.join(os.homedir(), p.slice(2)) : p;
}

export interface ValidateOptions {
  /**
   * YAML parser. Defaults to `Bun.YAML.parse`; Vitest runs under Node,
   * where tests inject `JSON.parse` (JSON is valid YAML).
   */
  parseYaml?: (text: string) => unknown;
}

/**
 * Validates `dir` as a game package with id `id` (defaults to the folder
 * name). Never throws for package problems - they land in `errors`.
 */
export function validatePackage(
  dir: string,
  id: string = path.basename(dir),
  options: ValidateOptions = {},
): PackageReport {
  const parseYaml = options.parseYaml ?? ((text: string) => Bun.YAML.parse(text));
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

  const manifestPath = path.join(dir, MANIFEST_FILE);
  let raw: string;
  try {
    raw = fs.readFileSync(manifestPath, 'utf8');
  } catch (err) {
    errors.push(`cannot read ${MANIFEST_FILE}: ${(err as Error).message}`);
    return report;
  }

  let manifest: unknown;
  try {
    manifest = parseYaml(raw);
  } catch (err) {
    errors.push(`${MANIFEST_FILE} is not valid YAML: ${(err as Error).message}`);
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
  optionalString('qrLabel');

  const country = manifest.country;
  if (country !== undefined && country !== null) {
    const codes = typeof country === 'string' ? [country] : country;
    if (!isStringList(codes)) {
      errors.push("'country' must be a string or a list of strings");
    } else {
      for (const c of codes) {
        if (!/^[A-Za-z]{2}$/.test(c))
          warnings.push(`country '${c}' is not an ISO 3166-1 alpha-2 code - shown as plain text`);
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
    launchers.forEach((opt, i) => validateLaunchOption(opt, i, launchers.length, dir, report));
  }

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

  const helpName = listFiles(dir).get(HELP_FILE);
  if (helpName) {
    try {
      inventory.helpMd = fs.readFileSync(path.join(dir, helpName), 'utf8').trim() !== '';
      if (!inventory.helpMd) warnings.push(`${HELP_FILE} is empty (ignored)`);
    } catch (err) {
      warnings.push(`cannot read ${HELP_FILE}: ${(err as Error).message}`);
    }
  }

  return report;
}

function validateLaunchOption(
  opt: unknown,
  i: number,
  total: number,
  dir: string,
  report: PackageReport,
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

  for (const key of ['label', 'description']) {
    if (opt[key] !== undefined && opt[key] !== null && typeof opt[key] !== 'string')
      errors.push(`${where}.${key} must be a string`);
  }
  if (total > 1) {
    if (!label?.trim()) warnings.push(`${where} has no 'label' - shown as "Option ${i + 1}"`);
    if (typeof opt.description !== 'string' || !opt.description.trim())
      warnings.push(`${where} has no 'description'`);
  }

  if (typeof type !== 'string' || !(type in LAUNCHER_FIELDS)) {
    errors.push(
      `${where}.type must be one of ${Object.keys(LAUNCHER_FIELDS).join(', ')} (got ${JSON.stringify(type)})`,
    );
    return;
  }
  const spec = LAUNCHER_FIELDS[type];
  const known = new Set(['type', 'label', 'description', ...spec.required, ...spec.optional]);
  for (const key of Object.keys(opt)) {
    if (!known.has(key)) warnings.push(`${where}: '${key}' is not used by type '${type}'`);
  }
  for (const key of spec.required) {
    if (opt[key] === undefined || opt[key] === null) errors.push(`${where} (${type}) needs '${key}'`);
  }

  for (const key of ['path', 'isoPath', 'exe', 'workingDir', 'prefix']) {
    if (key in opt && opt[key] !== null && typeof opt[key] !== 'string')
      errors.push(`${where}.${key} must be a string`);
  }
  for (const key of ['args', 'extraArgs']) {
    if (key in opt && opt[key] !== null && !isStringList(opt[key]))
      errors.push(`${where}.${key} must be a list of strings`);
  }
  if (type === 'steam' && 'appId' in opt) {
    const id = opt.appId;
    if (typeof id !== 'number' || !Number.isInteger(id) || id < 0)
      errors.push(`${where}.appId must be a positive whole number`);
  }
  if (type === 'proton' && opt.extraEnv !== undefined && opt.extraEnv !== null) {
    if (!isPlainObject(opt.extraEnv) || !Object.values(opt.extraEnv).every((v) => typeof v === 'string'))
      errors.push(`${where}.extraEnv must map variable names to string values`);
  }

  // Files the package is expected to ship: warn if they aren't there.
  const shipped = (rel: unknown, what: string) => {
    if (typeof rel !== 'string') return;
    const expanded = expandTilde(rel);
    if (path.isAbsolute(expanded)) return;
    if (!fs.existsSync(path.join(dir, expanded)))
      warnings.push(`${where}: ${what} '${rel}' not found inside the package`);
  };
  if (type === 'executable' && typeof opt.path === 'string') {
    const expanded = expandTilde(opt.path);
    if (!path.isAbsolute(expanded) && expanded.includes('/')) shipped(opt.path, 'path');
  }
  if (type === 'pcsx2' || type === 'duckstation') shipped(opt.isoPath, 'isoPath');
  if (type === 'proton') shipped(opt.exe, 'exe');
}

/** Multi-line human summary of a report. */
export function formatReport(report: PackageReport): string {
  const { inventory: inv } = report;
  const lines: string[] = [];
  const status = report.errors.length > 0 ? 'INVALID' : 'OK';
  lines.push(`${status}  ${report.id}  (${report.dir})`);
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
  for (const e of report.errors) lines.push(`  error:   ${e}`);
  for (const w of report.warnings) lines.push(`  warning: ${w}`);
  return lines.join('\n');
}

/**
 * Where installed packages live: `./games` when a dev `./config.yaml` sits
 * in the working directory (the launcher's dev-build lookup), otherwise
 * `games/` in the launcher's app data directory.
 */
export function defaultGamesDir(
  cwd: string = process.cwd(),
  env: NodeJS.ProcessEnv = process.env,
  home: string = os.homedir(),
): string {
  if (fs.existsSync(path.join(cwd, 'config.yaml'))) return path.join(cwd, 'games');
  const xdg = env.XDG_DATA_HOME;
  const dataHome = xdg && path.isAbsolute(xdg) ? xdg : path.join(home, '.local', 'share');
  return path.join(dataHome, 'bar.side-quest.launcher', 'games');
}
