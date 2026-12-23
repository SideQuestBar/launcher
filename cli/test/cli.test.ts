// SPDX-License-Identifier: GPL-3.0-or-later
// The commands end to end, run as a subprocess (stdin piped for the
// interactive ones). Neither store is called: `steam` and `itch` only get
// their argument-parsing paths exercised here.

import { afterEach, beforeEach, describe, expect, it } from 'bun:test';
import fs from 'node:fs';
import path from 'node:path';
import { MINIMAL, makePackage, runCli, tempDir, touch } from './helpers';

let root: string;

beforeEach(() => {
  root = tempDir();
});

afterEach(() => {
  fs.rmSync(root, { recursive: true, force: true });
});

const posixOnly = it.skipIf(process.platform === 'win32');

describe('side-launcher-cli', () => {
  it('prints usage without a command and for unknown ones', async () => {
    expect((await runCli([])).code).toBe(2);
    const unknown = await runCli(['frobnicate']);
    expect(unknown.code).toBe(2);
    expect(unknown.stderr).toContain("unknown command 'frobnicate'");
    expect((await runCli(['--help'])).code).toBe(0);
    expect((await runCli(['--version'])).stdout.trim()).toMatch(/^\d+\.\d+\.\d+/);
  });

  it('check: reports OK / INVALID per package and exits 1 on errors', async () => {
    const good = makePackage(root, 'celeste', MINIMAL);
    touch(good, 'cover.jpg');
    const { title: _, ...broken } = MINIMAL;
    makePackage(root, 'broken', broken);
    const res = await runCli(['check', root]);
    expect(res.code).toBe(1);
    expect(res.stdout).toContain('INVALID  broken');
    expect(res.stdout).toContain("error:   missing required field 'title'");
    expect(res.stdout).toContain('OK  celeste');
    expect((await runCli(['check', good])).code).toBe(0);
  });

  it('check: handles a missing input and a folder without a manifest', async () => {
    const res = await runCli(['check', path.join(root, 'nope')]);
    expect(res.code).toBe(1);
    expect(res.stderr).toContain('does not exist');
    fs.mkdirSync(path.join(root, 'empty'));
    expect((await runCli(['check', path.join(root, 'empty')])).stderr).toContain(
      'no manifest.yaml',
    );
  });

  it('pack then install: round-trips a package through a zip', async () => {
    const pkgDir = makePackage(root, 'celeste', MINIMAL);
    touch(pkgDir, 'cover.jpg');
    touch(pkgDir, '.DS_Store');
    const zip = path.join(root, 'celeste.zip');
    const packed = await runCli(['pack', pkgDir, '--out', zip]);
    expect(packed.code).toBe(0);
    expect(packed.stdout).toContain('Packed');
    expect(fs.existsSync(zip)).toBe(true);

    const gamesDir = path.join(root, 'games');
    const installed = await runCli(['install', zip, '--games-dir', gamesDir]);
    expect(installed.code).toBe(0);
    expect(installed.stdout).toContain(`Installed to ${path.join(gamesDir, 'celeste')}`);
    expect(fs.existsSync(path.join(gamesDir, 'celeste', 'cover.jpg'))).toBe(true);
    expect(fs.existsSync(path.join(gamesDir, 'celeste', '.DS_Store'))).toBe(false);
    expect(`${packed.stderr}${installed.stderr}`).not.toContain('ExperimentalWarning');

    const again = await runCli(['install', zip, '--games-dir', gamesDir]);
    expect(again.code).toBe(1);
    expect(again.stderr).toContain('--force');
    expect(fs.existsSync(path.join(gamesDir, 'celeste', 'cover.jpg'))).toBe(true);

    touch(gamesDir, 'celeste/stale.txt');
    const forced = await runCli(['install', zip, '--games-dir', gamesDir, '--force']);
    expect(forced.code).toBe(0);
    expect(forced.stderr).toContain('warning: replacing the existing package');
    expect(fs.existsSync(path.join(gamesDir, 'celeste', 'stale.txt'))).toBe(false);
    expect(fs.existsSync(path.join(gamesDir, 'celeste', 'cover.jpg'))).toBe(true);
  });

  it('install: refuses an invalid package and can file a game under a category', async () => {
    const { developer: _, ...broken } = MINIMAL;
    const bad = makePackage(root, 'bad', broken);
    const gamesDir = path.join(root, 'games');
    const res = await runCli(['install', bad, '--games-dir', gamesDir]);
    expect(res.code).toBe(1);
    expect(fs.existsSync(path.join(gamesDir, 'bad'))).toBe(false);

    const good = makePackage(root, 'celeste', MINIMAL);
    const config = touch(
      root,
      'config.yaml',
      'categories:\n  - label: Indie\n    games: [hollow-knight]\n',
    );
    const ok = await runCli(['install', good, '--games-dir', gamesDir, '--category', 'Indie']);
    expect(ok.code).toBe(0);
    expect(fs.readFileSync(config, 'utf8')).toContain('games: [hollow-knight, celeste]');
  });

  it('install: leaves a config.yaml it cannot edit alone and says what to add', async () => {
    const good = makePackage(root, 'celeste', MINIMAL);
    const gamesDir = path.join(root, 'appdata', 'games');
    const text = 'categories: [{ label: Indie, games: [hollow-knight] }]\n';
    const config = touch(path.join(root, 'appdata'), 'config.yaml', text);
    const res = await runCli(['install', good, '--games-dir', gamesDir, '--category', 'Indie']);
    expect(res.code).toBe(1);
    expect(res.stdout).toContain('Installed to');
    expect(res.stderr).toContain("'celeste' is installed, but not listed in 'Indie'");
    expect(res.stdout).toContain('[..., celeste]');
    expect(fs.readFileSync(config, 'utf8')).toBe(text);
  });

  posixOnly('install: keeps config.yaml whole on a full disk', async () => {
    const good = makePackage(root, 'celeste', MINIMAL);
    const gamesDir = path.join(root, 'appdata', 'games');
    const text = `categories: []\n${'# a comment to keep\n'.repeat(200)}`;
    const config = touch(path.join(root, 'appdata'), 'config.yaml', text);
    const args = ['install', good, '--games-dir', gamesDir, '--category', 'Indie'];
    const res = await runCli(args, { maxFileKiB: 1 });
    expect(res.code).toBe(1);
    expect(res.stderr).toContain("'celeste' is installed, but not listed in 'Indie'");
    expect(fs.readFileSync(config, 'utf8')).toBe(text);
    expect(fs.readdirSync(path.join(root, 'appdata')).sort()).toEqual(['config.yaml', 'games']);
  });

  posixOnly('install: keeps the permissions of config.yaml and the link to it', async () => {
    const good = makePackage(root, 'celeste', MINIMAL);
    const gamesDir = path.join(root, 'appdata', 'games');
    const config = touch(root, 'etc/station.yaml', 'categories: []\n');
    fs.chmodSync(config, 0o600);
    fs.mkdirSync(path.join(root, 'appdata'));
    fs.symlinkSync('../etc/station.yaml', path.join(root, 'appdata', 'config.yaml'));
    const res = await runCli(['install', good, '--games-dir', gamesDir, '--category', 'Indie']);
    expect(res.code).toBe(0);
    expect(fs.readlinkSync(path.join(root, 'appdata', 'config.yaml'))).toBe('../etc/station.yaml');
    expect(fs.readFileSync(config, 'utf8')).toContain('celeste');
    expect(fs.statSync(config).mode & 0o777).toBe(0o600);
    expect(fs.readdirSync(path.join(root, 'etc'))).toEqual(['station.yaml']);
  });

  posixOnly('install: leaves nothing behind when the copy fails', async () => {
    const good = makePackage(root, 'celeste', MINIMAL);
    touch(good, 'data.bin', new Uint8Array(200_000));
    const gamesDir = path.join(root, 'games');
    const res = await runCli(['install', good, '--games-dir', gamesDir], { maxFileKiB: 64 });
    expect(res.code).toBe(1);
    expect(fs.readdirSync(gamesDir)).toEqual([]);
  });

  it('install: removes what a run that was cut off left behind', async () => {
    const good = makePackage(root, 'celeste', MINIMAL);
    const gamesDir = path.join(root, 'games');
    for (const left of ['.celeste.install-1', '.celeste.old-22', '.celeste-2.install-1'])
      touch(gamesDir, `${left}/data.bin`);
    expect((await runCli(['install', good, '--games-dir', gamesDir])).code).toBe(0);
    expect(fs.readdirSync(gamesDir).sort()).toEqual(['.celeste-2.install-1', 'celeste']);
  });

  posixOnly('install: copies the folder a link leads to', async () => {
    const source = makePackage(root, 'celeste-1.2', MINIMAL);
    touch(source, 'Thumbs.db');
    fs.symlinkSync('celeste-1.2', path.join(root, 'celeste'));
    const gamesDir = path.join(root, 'games');
    const install = ['install', path.join(root, 'celeste'), '--games-dir', gamesDir];
    const installed = path.join(gamesDir, 'celeste');
    expect((await runCli(install)).code).toBe(0);
    expect(fs.lstatSync(installed).isDirectory()).toBe(true);
    expect(fs.readdirSync(installed)).toEqual(['manifest.yaml']);
    // Only the copy goes without the junk.
    expect(fs.readdirSync(source).sort()).toEqual(['Thumbs.db', 'manifest.yaml']);

    // A link that leads nowhere can be replaced, too.
    fs.rmSync(installed, { recursive: true });
    fs.symlinkSync('gone', installed);
    expect((await runCli(install)).stderr).toContain('already exists');
    expect((await runCli([...install, '--force'])).code).toBe(0);
    expect(fs.readdirSync(gamesDir)).toEqual(['celeste']);
    expect(fs.readdirSync(installed)).toEqual(['manifest.yaml']);
  });

  posixOnly('install: refuses a zip that does not fit on the disk', async () => {
    const dir = makePackage(root, 'celeste', MINIMAL);
    touch(dir, 'zz-last.iso', new Uint8Array(100_000));
    const zip = path.join(root, 'celeste.zip');
    expect((await runCli(['pack', dir, '--out', zip])).code).toBe(0);
    const gamesDir = path.join(root, 'games');
    const res = await runCli(['install', zip, '--games-dir', gamesDir], { maxFileKiB: 64 });
    expect(res.code).toBe(1);
    expect(res.stderr).toContain('cannot extract');
    expect(fs.existsSync(gamesDir)).toBe(false);
  });

  posixOnly('pack: fails on a full disk instead of leaving half a zip', async () => {
    const dir = makePackage(root, 'celeste', MINIMAL);
    touch(dir, 'zz-last.iso', new Uint8Array(100_000));
    const out = path.join(root, 'celeste.zip');
    const res = await runCli(['pack', dir, '--out', out, '--store'], { maxFileKiB: 64 });
    expect(res.code).toBe(1);
    expect(res.stdout).not.toContain('Packed');
    expect(fs.readdirSync(root)).toEqual(['celeste']);
  });

  posixOnly('pack: keeps the zip it was to replace when that fails', async () => {
    const dir = makePackage(root, 'celeste', MINIMAL);
    touch(dir, 'zz-last.iso', new Uint8Array(100_000));
    const out = touch(root, 'celeste.zip', 'the zip before');
    const args = ['pack', dir, '--out', out, '--store', '--force'];
    expect((await runCli(args, { maxFileKiB: 64 })).code).toBe(1);
    expect(fs.readFileSync(out, 'utf8')).toBe('the zip before');
    expect(fs.readdirSync(root).sort()).toEqual(['celeste', 'celeste.zip']);
  });

  it('pack: refuses to write inside the package or over an existing zip', async () => {
    const pkgDir = makePackage(root, 'celeste', MINIMAL);
    const inside = await runCli(['pack', pkgDir, '--out', path.join(pkgDir, 'x.zip')]);
    expect(inside.code).toBe(1);
    expect(inside.stderr).toContain('outside the package');
    const zip = touch(root, 'celeste.zip', 'old');
    const clash = await runCli(['pack', pkgDir, '--out', zip]);
    expect(clash.code).toBe(1);
    expect(clash.stderr).toContain('--force');
  });

  it('new: writes a manifest from piped answers', async () => {
    const answers = [
      'Neon Derby', // title
      '', // id (default: neon-derby)
      'Side Quest Bar', // developer
      '', // publisher
      '2-4', // players
      'HU, gb', // country
      '2025', // releaseDate
      'Racing, Party', // tags
      'executable', // launcher type
      'bin/NeonDerby.x86_64', // path
      'Race your mates.', // description
      '', // qrUrl
    ].join('\n');
    const res = await runCli(['new', '--out', root], { stdin: `${answers}\n` });
    expect(res.code).toBe(0);
    const manifest = Bun.YAML.parse(
      fs.readFileSync(path.join(root, 'neon-derby', 'manifest.yaml'), 'utf8'),
    ) as Record<string, unknown>;
    expect(manifest).toMatchObject({
      title: 'Neon Derby',
      developer: 'Side Quest Bar',
      players: '2-4',
      country: ['HU', 'GB'],
      releaseDate: '2025',
      tags: ['Racing', 'Party'],
      description: 'Race your mates.\n',
      launchers: [{ label: 'Play', type: 'executable', path: 'bin/NeonDerby.x86_64' }],
    });
    expect(fs.existsSync(path.join(root, 'neon-derby', 'screenshots'))).toBe(true);
    expect(res.stdout).toContain('OK  neon-derby');
    expect(res.stdout).toContain("path 'bin/NeonDerby.x86_64' not found");
  });

  it('new: fails cleanly when stdin closes early', async () => {
    const res = await runCli(['new', '--out', root], { stdin: 'Only a title\n' });
    expect(res.code).toBe(1);
    expect(res.stderr).toContain('input closed');
  });

  it('steam: rejects an unparsable app id without touching the network', async () => {
    const res = await runCli(['steam', 'not-an-id', '--out', root]);
    expect(res.code).toBe(1);
    expect(res.stderr).toContain('numeric Steam app id');
  });

  it('itch: rejects a non-game URL without touching the network', async () => {
    const res = await runCli(['itch', 'https://itch.io/games/platformer', '--out', root]);
    expect(res.code).toBe(1);
    expect(res.stderr).toContain('not an itch.io game page');
    expect(fs.readdirSync(root)).toEqual([]);
  });

  it('lists itch in the top-level usage', async () => {
    const res = await runCli(['help']);
    expect(res.stdout).toContain('itch      scaffold a package from an itch.io game page');
    const help = await runCli(['itch', '--help']);
    expect(help.code).toBe(0);
    expect(help.stdout).toContain('Usage: side-launcher-cli itch');
  });

  it('scaffolds never offer to edit config.yaml', async () => {
    for (const cmd of ['new', 'steam', 'itch']) {
      const help = await runCli([cmd, '--help']);
      expect(help.stdout).not.toContain('--config');
      expect(help.stdout).not.toContain('category');
    }
  });
});
