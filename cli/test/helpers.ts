// SPDX-License-Identifier: GPL-3.0-or-later
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

export const MINIMAL = {
  title: 'Celeste',
  developer: 'Maddy Makes Games',
  players: 1,
  country: 'CA',
  releaseDate: 2018,
  launchers: [{ type: 'steam', appId: 504230 }],
};

export function tempDir(prefix = 'side-launcher-cli-test-'): string {
  return fs.mkdtempSync(path.join(os.tmpdir(), prefix));
}

/** Writes `<root>/<id>/manifest.yaml` from an object (JSON is valid YAML). */
export function makePackage(root: string, id: string, manifest: unknown): string {
  const dir = path.join(root, id);
  fs.mkdirSync(dir, { recursive: true });
  fs.writeFileSync(path.join(dir, 'manifest.yaml'), JSON.stringify(manifest));
  return dir;
}

export function touch(dir: string, rel: string, content: string | Uint8Array = 'x'): string {
  const full = path.join(dir, rel);
  fs.mkdirSync(path.dirname(full), { recursive: true });
  fs.writeFileSync(full, content);
  return full;
}

export const MAIN = path.join(import.meta.dir, '..', 'src', 'main.ts');

export interface RunResult {
  code: number;
  stdout: string;
  stderr: string;
}

/** Runs the CLI from source with the given args and optional piped stdin. */
export async function runCli(
  args: string[],
  options: { stdin?: string; cwd?: string } = {},
): Promise<RunResult> {
  const proc = Bun.spawn(['bun', MAIN, ...args], {
    cwd: options.cwd,
    stdin: options.stdin === undefined ? 'ignore' : new Response(options.stdin),
    stdout: 'pipe',
    stderr: 'pipe',
    env: { ...process.env, NO_COLOR: '1' },
  });
  const [stdout, stderr, code] = await Promise.all([
    new Response(proc.stdout).text(),
    new Response(proc.stderr).text(),
    proc.exited,
  ]);
  return { code, stdout, stderr };
}
