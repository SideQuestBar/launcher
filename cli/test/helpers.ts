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

/**
 * Runs the CLI with the given args and optional piped stdin: from source, or
 * the compiled executable that `SIDE_LAUNCHER_CLI_BIN` names. `maxFileKiB`
 * stands in for a full disk: no file it writes gets larger (not on Windows).
 */
export async function runCli(
  args: string[],
  options: { stdin?: string; cwd?: string; maxFileKiB?: number } = {},
): Promise<RunResult> {
  const bin = process.env.SIDE_LAUNCHER_CLI_BIN;
  const limited = ['bash', '-c', `trap '' XFSZ; ulimit -f ${options.maxFileKiB}; exec "$@"`, 'cli'];
  const command = [...(options.maxFileKiB ? limited : []), ...(bin ? [bin] : ['bun', MAIN])];
  const proc = Bun.spawn([...command, ...args], {
    cwd: options.cwd,
    stdin: options.stdin === undefined ? 'ignore' : new Response(options.stdin),
    stdout: 'pipe',
    stderr: 'pipe',
    env: { ...process.env, NO_COLOR: '1' },
  });
  return Promise.allKeyed({
    code: proc.exited,
    stdout: new Response(proc.stdout).text(),
    stderr: new Response(proc.stderr).text(),
  });
}
