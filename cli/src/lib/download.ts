// SPDX-License-Identifier: GPL-3.0-or-later
// Artwork downloads shared by the store scaffolds (`steam`, `itch`).

import fs from 'node:fs';
import path from 'node:path';
import { fetchOk } from './http';
import { sniffImage } from './images';
import { IMAGE_EXTENSIONS } from './package';
import { info } from './ui';

export interface Download {
  label: string;
  url: string;
  /** Path inside the package without extension; the sniffed one is appended. */
  stem: string;
}

function isGif(bytes: Uint8Array): boolean {
  return bytes.length >= 4 && String.fromCharCode(...bytes.subarray(0, 4)) === 'GIF8';
}

/** Downloads an image and stores it under `stem.<real extension>`. */
export async function downloadImage(url: string, dir: string, stem: string): Promise<string> {
  const res = await fetchOk(url);
  const bytes = new Uint8Array(await res.arrayBuffer());
  const ext = sniffImage(bytes);
  if (!ext) {
    throw new Error(
      isGif(bytes)
        ? 'animated GIF - the launcher needs JPEG, PNG or WebP'
        : 'not a JPEG, PNG or WebP image',
    );
  }
  const rel = `${stem}.${ext}`;
  await Bun.write(path.join(dir, rel), bytes);
  return rel;
}

/**
 * Downloads every planned image the package doesn't have yet, reporting each
 * line; a failure never aborts the scaffold.
 */
export async function downloadAll(plan: Download[], dir: string): Promise<void> {
  for (const item of plan) {
    const own = IMAGE_EXTENSIONS.map((ext) => `${item.stem}.${ext}`).find((file) =>
      fs.existsSync(path.join(dir, file)),
    );
    if (own) {
      info(`Keeping ${own}, which is already there`);
      continue;
    }
    process.stdout.write(`Downloading ${item.label}… `);
    try {
      info(await downloadImage(item.url, dir, item.stem));
    } catch (err) {
      info(`FAILED (${(err as Error).message})`);
    }
  }
}
