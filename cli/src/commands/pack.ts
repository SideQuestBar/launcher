// SPDX-License-Identifier: GPL-3.0-or-later
import fs from 'node:fs';
import path from 'node:path';
import { parseArgs } from 'node:util';
import { formatReport, MANIFEST_FILE, validatePackage } from '../lib/package';
import { IGNORED_NAMES } from '../lib/paths';
import { error, fail, info, usage } from '../lib/ui';
import { writeZip } from '../lib/zip';

export const PACK_USAGE = `Usage: side-launcher-cli pack <package-folder> [options]

Validates the package, then zips it as <id>/... (the layout the launcher
operators expect) ready to send. Archiver junk (.DS_Store, Thumbs.db,
__MACOSX) and version-control folders are left out; Unix permission bits
are kept so packaged executables stay executable.

  -o, --out <file.zip>   output path (default: ./<id>.zip)
  --id <id>              use this game id instead of the folder name
  --force                overwrite an existing zip
  --store                don't compress (faster for already-compressed data)`;

/** Package contents that never belong in an archive. */
export const EXCLUDED_NAMES = new Set([...IGNORED_NAMES, '.git', '.svn', '.hg']);

export function includeInPackage(_rel: string, name: string): boolean {
  return !EXCLUDED_NAMES.has(name);
}

export async function runPack(argv: string[]): Promise<number> {
  const { values, positionals } = parseArgs({
    args: argv,
    options: {
      out: { type: 'string', short: 'o' },
      id: { type: 'string' },
      force: { type: 'boolean', default: false },
      store: { type: 'boolean', default: false },
      help: { type: 'boolean', short: 'h' },
    },
    allowPositionals: true,
  });
  if (values.help) {
    info(PACK_USAGE);
    return 0;
  }
  if (positionals.length !== 1) usage(PACK_USAGE);

  const root = path.resolve(positionals[0]);
  if (!fs.existsSync(path.join(root, MANIFEST_FILE)))
    fail(`'${positionals[0]}' has no ${MANIFEST_FILE} - point pack at the package folder itself`);
  const id = values.id ?? path.basename(root);
  const report = validatePackage(root, id);
  report.dir = positionals[0];
  info(formatReport(report));
  if (report.errors.length > 0) {
    error('\nNot packed: fix the errors above first.');
    return 1;
  }

  const out = path.resolve(values.out ?? `${id}.zip`);
  if (fs.existsSync(out) && !values.force)
    fail(`'${out}' already exists - pass --force to overwrite`);
  if (path.resolve(path.dirname(out)) === root || out.startsWith(`${root}${path.sep}`))
    fail('the zip must be written outside the package folder (use --out)');
  const count = await writeZip(root, out, {
    prefix: id,
    include: includeInPackage,
    level: values.store ? 0 : 6,
  });
  const size = Bun.file(out).size;
  info(`\nPacked ${count} entries into ${out} (${formatBytes(size)})`);
  return 0;
}

export function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  const units = ['KiB', 'MiB', 'GiB'];
  let v = n / 1024;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v.toFixed(v >= 100 ? 0 : 1)} ${units[i]}`;
}
