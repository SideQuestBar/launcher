// SPDX-License-Identifier: GPL-3.0-or-later
// The tail shared by the store scaffolds: manifest write and validation.
// A scaffold only ever produces the package folder; filing the game under a
// category is the operator's job (`install --category`).

import path from 'node:path';
import { type ManifestDraft, renderManifest } from '../lib/manifest';
import { formatReport, MANIFEST_FILE, validatePackage } from '../lib/package';
import { defaultScaffoldDir } from '../lib/paths';
import { ask } from '../lib/prompt';
import { info } from '../lib/ui';

export function resolveOutDir(out: string | undefined): string {
  return path.resolve(out ?? defaultScaffoldDir());
}

export async function askScreenshotCount(available: number): Promise<number> {
  const answer = await ask(
    `screenshots to download (0-${available})`,
    String(Math.min(6, available)),
  );
  return Math.max(0, Math.min(available, Number.parseInt(answer, 10) || 0));
}

export function shipSteps(id: string): string {
  return `Then run \`side-launcher-cli check ${id}\` and \`side-launcher-cli pack ${id}\` to produce the zip to send.`;
}

/** Writes the manifest, validates the package and prints the notes plus how to ship it. */
export async function finishScaffold(
  dir: string,
  id: string,
  draft: ManifestDraft,
  notes: string[],
): Promise<number> {
  await Bun.write(path.join(dir, MANIFEST_FILE), renderManifest(draft));
  const report = validatePackage(dir, id);
  info(`\n${formatReport(report)}\n`);
  for (const note of notes) info(note);
  info(`\n${shipSteps(id)}`);
  return report.errors.length === 0 ? 0 : 1;
}
