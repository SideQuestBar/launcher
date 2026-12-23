// @vitest-environment node
// SPDX-License-Identifier: GPL-3.0-or-later
// The downloads of system-updates.sh with stand-ins for the package managers:
// no root, no network, and nothing outside a temporary folder is touched.

import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';

const [functions] = fs
  .readFileSync(path.join(import.meta.dirname, 'system-updates.sh'), 'utf8')
  .split('# ── main ─');

let dir: string;
const file = (name: string) => path.join(dir, name);

/** What the script runs instead of the program `name`, in sh. */
function program(name: string, body: string) {
  fs.writeFileSync(file(`bin/${name}`), `#!/bin/sh\n${body}\n`, { mode: 0o755 });
}

/** Runs the download of `family`; returns the state the launcher reads. */
function download(family: string): Record<string, string> {
  const script = `${functions}
    STATE_DIR=${dir} STATE=${file('state')} LOG=${file('log')} PACMAN_DB=${file('pacman-db')}
    family() { echo ${family}; }
    cmd_download`;
  spawnSync('bash', ['-c', script], {
    env: { ...process.env, PATH: `${file('bin')}:${process.env.PATH}` },
  });
  const lines = fs.readFileSync(file('state'), 'utf8').trim().split('\n');
  return Object.fromEntries(lines.map((line) => line.split(/=(.*)/).slice(0, 2)));
}

beforeEach(() => {
  dir = fs.mkdtempSync(path.join(os.tmpdir(), 'sidelauncher-updates-'));
  fs.mkdirSync(file('bin'));
  for (const name of ['apt-get', 'dpkg', 'dnf', 'pacman', 'pacman-conf', 'fuser'])
    program(name, 'echo "error: unexpected $0 $*" >&2; exit 99');
});
afterEach(() => fs.rmSync(dir, { recursive: true, force: true }));

describe('system-updates.sh download on Fedora', () => {
  it('fails with the reason when no mirror can be reached', () => {
    program('dnf', `echo "Failed to download metadata for repository 'updates'" >&2; exit 1`);
    expect(download('fedora')).toMatchObject({
      phase: 'failed',
      error: expect.stringContaining('Failed to download metadata'),
    });
  });

  it.each([
    ['nothing', '', { phase: 'none', packages: '0' }],
    [
      'a package twice',
      'bash.x86_64\nvim.x86_64\nbash.x86_64\n',
      { phase: 'ready', packages: '2' },
    ],
  ])('counts %s that is pending', (_what, pending, state) => {
    program('dnf', `case "$*" in *repoquery*) printf '${pending}' ;; esac`);
    expect(download('fedora')).toMatchObject(state);
  });
});

describe('system-updates.sh download on Debian', () => {
  beforeEach(() => {
    // By default, apt-get only warns when it reaches no mirror.
    program(
      'apt-get',
      `case "$*" in
        *Error-Mode=any*update) [ ! -e ${file('offline')} ] || { echo "E: Failed to fetch" >&2; exit 100; } ;;
        *update) ;;
        *) [ ! -e ${file('interrupted')} ] || { echo "E: dpkg was interrupted" >&2; exit 100; } ;;
      esac
      case "$*" in *"-s upgrade"*) echo "Inst tzdata [1] (2 Debian:13 [all])"; echo "Conf tzdata" ;; esac`,
    );
  });

  it('leaves dpkg alone when all is well', () => {
    expect(download('debian')).toMatchObject({ phase: 'ready', packages: '1', error: '' });
  });

  it('finishes an installation that a power cut interrupted', () => {
    fs.writeFileSync(file('interrupted'), '');
    program('dpkg', `case "$*" in "--configure -a"*) rm ${file('interrupted')} ;; esac`);
    expect(download('debian')).toMatchObject({ phase: 'ready', packages: '1' });
  });

  it('fails when no mirror can be reached', () => {
    fs.writeFileSync(file('offline'), '');
    expect(download('debian')).toMatchObject({ phase: 'failed', error: 'E: Failed to fetch ' });
  });
});

describe('system-updates.sh download on Arch with a new keyring', () => {
  const lock = () => file('db/db.lck');

  beforeEach(() => {
    fs.mkdirSync(file('db'));
    fs.writeFileSync(lock(), '');
    program('pacman-conf', `echo ${file('db')}/`);
    program(
      'pacman',
      `case "$*" in
        *"-Su --print"*|*-Quq) echo archlinux-keyring ;;
        *"-S --print"*) echo "file://${file('archlinux-keyring.pkg.tar.zst')}" ;;
        "-U "*) [ ! -e ${lock()} ] || { echo "error: could not lock database" >&2; exit 1; } ;;
      esac`,
    );
  });

  it('removes a lock that a power cut left behind', () => {
    program('fuser', 'exit 1');
    expect(download('arch')).toMatchObject({ phase: 'ready', packages: '1' });
    expect(fs.existsSync(lock())).toBe(false);
  });

  it('keeps the lock of a pacman that is at work', () => {
    program('fuser', 'exit 0');
    expect(download('arch')).toMatchObject({
      phase: 'failed',
      error: 'error: could not lock database ',
    });
    expect(fs.existsSync(lock())).toBe(true);
  });
});
