// SPDX-License-Identifier: GPL-3.0-or-later
import fs from 'node:fs';
import path from 'node:path';
import { parseArgs } from 'node:util';
import { renderManifest } from '../lib/manifest';
import {
  formatReport,
  isKnownCountry,
  isValidGameId,
  LAUNCHER_TYPES,
  type LauncherType,
  MANIFEST_FILE,
  validatePackage,
} from '../lib/package';
import { defaultScaffoldDir } from '../lib/paths';
import { acceptDefaults, ask, askChoice, askList, askRequired } from '../lib/prompt';
import { slugifyTitle } from '../lib/steam';
import { fail, info, paint } from '../lib/ui';
import { shipSteps } from './scaffold';

export const NEW_USAGE = `Usage: side-launcher-cli new [options]

Asks for the game's details and writes a package folder with a
manifest.yaml to fill in further, plus the folders for screenshots.

  --out <dir>   parent folder for the package (default: ./games next to a
                ./config.yaml, else the current directory)
  --yes         accept every default without asking`;

export async function askCountries(label: string, defaults: string[] = []): Promise<string[]> {
  for (;;) {
    const codes = (await askList(label, defaults)).map((c) => c.toUpperCase());
    const unknown = codes.filter((c) => !isKnownCountry(c));
    if (unknown.length === 0) return codes;
    console.error(
      `  ! unknown code(s) ${unknown.join(', ')} - use ISO 3166-1 alpha-2 codes such as GB, US, HU (ENG/SCT/WAL also work)`,
    );
  }
}

export async function askGameId(outDir: string, suggested: string): Promise<string> {
  for (;;) {
    const id = await askRequired('id (package folder name, kebab-case)', suggested);
    if (!isValidGameId(id)) {
      console.error(
        "  ! ids may only contain letters, digits, '-', '_' and '.' and must start with a letter or digit",
      );
      continue;
    }
    if (fs.existsSync(path.join(outDir, id, MANIFEST_FILE))) {
      console.error(`  ! ${path.join(outDir, id)} already has a manifest - pick another id`);
      continue;
    }
    return id;
  }
}

export async function askLauncher(id: string): Promise<Record<string, unknown>> {
  const type: LauncherType = await askChoice('launcher type', LAUNCHER_TYPES, 'executable');
  const launcher: Record<string, unknown> = { label: 'Play', type };
  switch (type) {
    case 'executable':
      launcher.path = await askRequired(
        'path (relative to the package, e.g. bin/Game.x86_64)',
        `bin/${id}`,
      );
      break;
    case 'steam': {
      for (;;) {
        const raw = await askRequired('Steam appId');
        if (/^\d+$/.test(raw)) {
          launcher.appId = Number(raw);
          break;
        }
        console.error('  ! the appId is the number in the store URL');
      }
      break;
    }
    case 'pcsx2':
    case 'duckstation':
      launcher.isoPath = await askRequired('isoPath (relative to the package)', `${id}.iso`);
      break;
    case 'proton':
      launcher.exe = await askRequired('exe (relative to the package)', `bin/${id}.exe`);
      break;
  }
  return launcher;
}

export function nextSteps(dir: string, id: string): string {
  return [
    '',
    `Next, add the artwork to ${dir}:`,
    '  cover.jpg            square tile for the carousel (~600 × 600)',
    '  background.jpg       16:9 backdrop (1920 × 1080)',
    '  screenshots/1.jpg    numbered screenshots, 16:9',
    '  logo.png             optional transparent title art',
    '  help.md              optional rules / controls page',
    '',
    shipSteps(id),
  ].join('\n');
}

export async function runNew(argv: string[]): Promise<number> {
  const { values } = parseArgs({
    args: argv,
    options: {
      out: { type: 'string' },
      yes: { type: 'boolean', default: false },
      help: { type: 'boolean', short: 'h' },
    },
    allowPositionals: false,
  });
  if (values.help) {
    info(NEW_USAGE);
    return 0;
  }
  acceptDefaults(values.yes);
  const outDir = path.resolve(values.out ?? defaultScaffoldDir());

  const title = await askRequired('title');
  const id = await askGameId(outDir, slugifyTitle(title));
  const developer = await askRequired('developer');
  const publisher = await ask('publisher (blank to omit)');
  const players = await askRequired('players (e.g. 1, 1-2, 2-4)', '1');
  const country = await askCountries('country (ISO codes, comma-separated; blank to omit)');
  const releaseDate = await askRequired(
    'releaseDate (year, or e.g. TBA)',
    String(new Date().getFullYear()),
  );
  const tags = await askList('tags (comma-separated; blank to omit)');
  const launcher = await askLauncher(id);
  const descriptionRaw = await ask('description (one paragraph; blank to omit)');
  const qrUrl = await ask('qrUrl (web page shown as a QR code; blank to omit)');
  const qrLabel = qrUrl ? await ask('qrLabel', 'Learn more') : '';

  const dir = path.join(outDir, id);
  if (fs.existsSync(path.join(dir, MANIFEST_FILE))) fail(`${dir} already has a manifest`);
  fs.mkdirSync(path.join(dir, 'screenshots'), { recursive: true });
  await Bun.write(
    path.join(dir, MANIFEST_FILE),
    renderManifest({
      title,
      developer,
      publisher,
      players,
      country,
      releaseDate,
      tags,
      qrUrl,
      qrLabel,
      description: descriptionRaw ? [descriptionRaw] : [],
      launchers: [launcher],
    }),
  );

  info('');
  info(formatReport(validatePackage(dir, id)));
  info(nextSteps(paint(dir, 'dim'), id));
  return 0;
}
