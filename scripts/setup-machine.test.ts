// @vitest-environment node
// SPDX-License-Identifier: GPL-3.0-or-later
// setup-machine.sh runs as root and writes in a home where any game can have
// put links. The test needs root too, for a user of its own: it runs in CI's
// container and is skipped elsewhere.

import { execFileSync, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';

const USER = 'nobody';
const [functions] = fs
  .readFileSync(path.join(import.meta.dirname, 'setup-machine.sh'), 'utf8')
  .split('# ── main ─');

describe.skipIf(process.getuid?.() !== 0)('setup-machine.sh', () => {
  let base: string;
  let home: string;
  let outside: string;
  let uid: number;

  /** Runs the script's functions, without its main part. */
  function setup(commands: string) {
    const script = `${functions}
      KIOSK_USER=${USER} HOME_DIR=${home} CFG=${home}/.config CONFIG=${home}/config.yaml
      ${commands}`;
    return spawnSync('bash', ['-c', script], { encoding: 'utf8' });
  }

  function inHome(file: string, content: string, mode: number) {
    const full = path.join(home, file);
    execFileSync('runuser', ['-u', USER, '--', 'mkdir', '-p', path.dirname(full)]);
    fs.writeFileSync(full, content, { mode });
    fs.chmodSync(full, mode);
    fs.chownSync(full, uid, uid);
    return full;
  }

  beforeEach(() => {
    uid = Number(execFileSync('id', ['-u', USER], { encoding: 'utf8' }));
    base = fs.mkdtempSync(path.join(os.tmpdir(), 'sidelauncher-setup-'));
    fs.chmodSync(base, 0o755);
    home = path.join(base, 'home');
    outside = path.join(base, 'outside');
    fs.mkdirSync(home);
    fs.chownSync(home, uid, uid);
    fs.mkdirSync(outside);
    fs.writeFileSync(path.join(outside, 'secret'), 'root only', { mode: 0o600 });
    fs.writeFileSync(path.join(outside, 'system.conf'), 'of root', { mode: 0o644 });
  });
  afterEach(() => fs.rmSync(base, { recursive: true, force: true }));

  it('writes files that belong to the user, with the mode asked for', () => {
    const image = path.join(outside, 'secret');
    expect(setup(`install_as "$KIOSK_USER" 755 ${image} "$HOME_DIR/bin/launcher"`)).toMatchObject({
      status: 0,
    });
    const installed = path.join(home, 'bin/launcher');
    expect(fs.readFileSync(installed, 'utf8')).toBe('root only');
    expect(fs.statSync(installed)).toMatchObject({ uid, gid: uid, mode: 0o100755 });
    expect(fs.statSync(path.join(home, 'bin'))).toMatchObject({ uid });
    expect(fs.readdirSync(path.join(home, 'bin'))).toEqual(['launcher']);
  });

  it('changes settings and config files without touching the rest', () => {
    const ini = inHome('emulator.ini', '[UI]\nLang = de\n\n[MemoryCards]\nSlot1 = no\n', 0o640);
    const config = inHome('config.yaml', 'ui:\n  theme: dark\n', 0o600);
    const { status } = setup(`ini_set "$KIOSK_USER" ${ini} MemoryCards Slot1 yes
      append_or_show autostart $'autostart:\\n  enabled: true'`);
    expect(status).toBe(0);
    expect(fs.readFileSync(ini, 'utf8')).toBe('[UI]\nLang = de\n\n[MemoryCards]\nSlot1 = yes\n');
    expect(fs.statSync(ini)).toMatchObject({ uid, mode: 0o100640 });
    expect(fs.readFileSync(config, 'utf8')).toBe(
      'ui:\n  theme: dark\n\nautostart:\n  enabled: true\n',
    );
    expect(fs.statSync(config)).toMatchObject({ uid, mode: 0o100600 });
  });

  it('reports a PCSX2 game whose own settings choose a memory card', () => {
    inHome('.config/PCSX2/inis/PCSX2.ini', '[UI]\nSettingsVersion = 1\n', 0o644);
    inHome('.config/PCSX2/gamesettings/SLES-1.ini', '[MemoryCards]\nSlot1_Filename = a\n', 0o644);
    expect(setup('emulator_memory_cards').stdout).toContain("game's own settings");
  });

  // An installer's "log in automatically" is in /etc/sddm.conf, which SDDM
  // reads last: over a drop-in, the owner's account won.
  it.each([
    ['sddm', '/etc/sddm.conf', 'plasma.desktop'],
    ['plasmalogin', '/etc/plasmalogin.conf', 'plasma'],
  ])('sets up autologin for %s in %s', (manager, conf, session) => {
    const { stdout } = setup(`DRY_RUN=1
      detect_dm() { DM=${manager}; }
      kwriteconfig6() { :; }
      step_autologin`);
    expect(stdout).toContain(`kwriteconfig6 --file ${conf} --group Autologin --key User ${USER}\n`);
    expect(stdout).toContain(`--file ${conf} --group Autologin --key Session ${session}\n`);
  });

  it.each([
    ['a folder', '.config/autostart', '', 'hide_autostart org.kde.kdeconnect.daemon'],
    [
      'a settings file',
      'emulator.ini',
      'secret',
      'ini_set "$KIOSK_USER" "$HOME_DIR/emulator.ini" A b c',
    ],
    ['the config', 'config.yaml', 'system.conf', "append_or_show autostart 'autostart: {}'"],
  ])('does not follow a link in the place of %s', (_what, link, target, command) => {
    fs.mkdirSync(path.dirname(path.join(home, link)), { recursive: true });
    fs.symlinkSync(path.join(outside, target), path.join(home, link));
    expect(setup(command).status).not.toBe(0);
    expect(fs.readdirSync(outside).sort()).toEqual(['secret', 'system.conf']);
    expect(fs.readFileSync(path.join(outside, 'system.conf'), 'utf8')).toBe('of root');
    expect(fs.readlinkSync(path.join(home, link))).toBe(path.join(outside, target));
  });
});
