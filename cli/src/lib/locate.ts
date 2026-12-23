// SPDX-License-Identifier: GPL-3.0-or-later
// Finds the package root inside a zip or a folder and the game id it implies.

import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { MANIFEST_FILE } from './package';
import { IGNORED_NAMES } from './paths';
import { fail, warn } from './ui';
import { extractZip } from './zip';

export interface Located {
  root: string;
  id: string;
  /** Temp extraction dir to clean up afterwards. */
  temp?: string;
}

export function isZipFile(input: string): boolean {
  return fs.statSync(input).isFile();
}

export async function locate(input: string): Promise<Located> {
  if (!fs.existsSync(input)) fail(`'${input}' does not exist`);
  const zip = isZipFile(input);
  let base: string;
  let temp: string | undefined;
  if (zip) {
    temp = fs.mkdtempSync(path.join(os.tmpdir(), 'side-launcher-cli-'));
    base = temp;
    const remove = () => fs.rmSync(base, { recursive: true, force: true });
    // Ctrl+C would leave gigabytes there, often in memory.
    const stop = (signal: NodeJS.Signals) => {
      try {
        remove();
      } finally {
        process.exit(128 + os.constants.signals[signal]);
      }
    };
    process.on('SIGINT', stop);
    process.on('SIGTERM', stop);
    try {
      await extractZip(input, temp, { onSkip: warn });
    } catch (err) {
      remove();
      fail(`cannot extract '${input}': ${(err as Error).message}`);
    } finally {
      process.off('SIGINT', stop);
      process.off('SIGTERM', stop);
    }
  } else {
    base = path.resolve(input);
  }

  try {
    if (fs.existsSync(path.join(base, MANIFEST_FILE))) {
      // Zipped flat (contents at the archive root): the zip name is the id.
      const id = zip ? path.basename(input).replace(/\.zip$/i, '') : path.basename(base);
      return { root: base, id, temp };
    }
    const top = fs
      .readdirSync(base, { withFileTypes: true })
      .filter((e) => !IGNORED_NAMES.has(e.name));
    if (
      top.length === 1 &&
      top[0].isDirectory() &&
      fs.existsSync(path.join(base, top[0].name, MANIFEST_FILE))
    ) {
      return { root: path.join(base, top[0].name), id: top[0].name, temp };
    }
    return fail(
      `no ${MANIFEST_FILE} found in '${input}' - it must sit at the package root ` +
        '(or inside a single top-level folder named after the game id)',
    );
  } catch (err) {
    if (temp) fs.rmSync(temp, { recursive: true, force: true });
    throw err;
  }
}

export function cleanup(located: Located): void {
  if (located.temp) fs.rmSync(located.temp, { recursive: true, force: true });
}

/**
 * A directory without its own manifest expands to the sub-folders that have
 * one, so `side-launcher-cli check games/` checks a whole installed library.
 */
export function expandInputs(inputs: string[]): string[] {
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
