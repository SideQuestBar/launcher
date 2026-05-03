// SPDX-License-Identifier: GPL-3.0-or-later
//
// WebdriverIO configuration for SideLauncher E2E tests.
//
// Stack:
//   - tauri-driver: launches the launcher debug binary and proxies to
//     WebKitWebDriver (the only browser driver Tauri-on-Linux supports).
//   - python-evdev virtual-pad daemon: feeds gilrs synthetic events via a
//     real /dev/uinput device.
//   - WebdriverIO + Mocha + Allure: test runner, BDD specs, HTML report.
//
// Run with:   bun run test:e2e   (from the repo root)
// See docs/testing-setup.md for the one-time machine prerequisites.

import { type ChildProcessWithoutNullStreams, spawn, spawnSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { homedir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import type { Options } from '@wdio/types';
import { Pad, setPad } from './test/support/pad.js';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(__dirname, '..');
const padScript = path.join(__dirname, 'tools', 'virtual_pad_daemon.py');
// `cargo build` in debug mode produces this binary; the launcher's
// crate name is `sidequest-launcher` (Cargo.toml [package].name).
const launcherBinary = path.join(repoRoot, 'src-tauri', 'target', 'debug', 'sidequest-launcher');

let tauriDriver: ChildProcessWithoutNullStreams | undefined;

export const config: Options.Testrunner = {
  runner: 'local',
  hostname: '127.0.0.1',
  port: 4444,

  specs: ['./test/specs/**/*.e2e.ts'],
  maxInstances: 1,

  capabilities: [
    {
      // wry is the user-agent label tauri-driver uses.
      browserName: 'wry',
      // biome-ignore lint/suspicious/noExplicitAny: tauri:options is not in @wdio/types
      'tauri:options': { application: launcherBinary } as any,
    },
  ],

  logLevel: 'warn',
  bail: 0,
  waitforTimeout: 10_000,
  connectionRetryTimeout: 90_000,
  connectionRetryCount: 3,

  framework: 'mocha',
  reporters: [
    'spec',
    [
      'allure',
      {
        outputDir: 'allure-results',
        disableWebdriverStepsReporting: false,
        disableWebdriverScreenshotsReporting: false,
      },
    ],
  ],
  mochaOpts: {
    ui: 'bdd',
    timeout: 60_000,
  },

  // ── Lifecycle hooks ─────────────────────────────────────────────────────

  /** Ensure the debug build exists before the session starts. */
  onPrepare(_, capabilities) {
    if (!Array.isArray(capabilities) || capabilities.length === 0) {
      throw new Error('no capabilities defined');
    }
    // Build the launcher in debug mode if the binary is missing. We do
    // NOT force a rebuild on every run - that would be a 2-minute hit per
    // session. Developers run `cargo build` themselves when iterating.
    if (!existsSync(launcherBinary)) {
      console.log(`[wdio] debug binary missing at ${launcherBinary} - running cargo build`);
      const build = spawnSync('cargo', ['build'], {
        cwd: path.join(repoRoot, 'src-tauri'),
        stdio: 'inherit',
      });
      if (build.status !== 0) throw new Error('cargo build failed');
    }
  },

  /** Spawn the virtual-pad daemon BEFORE tauri-driver so gilrs picks it
   *  up on first enumeration. Then spawn tauri-driver. */
  async beforeSession() {
    const pad = new Pad(padScript);
    await pad.waitReady();
    setPad(pad);

    tauriDriver = spawn(path.join(homedir(), '.cargo', 'bin', 'tauri-driver'), [], {
      stdio: ['ignore', 'pipe', 'pipe'],
    });
    tauriDriver.stdout.on('data', (d) => process.stdout.write(`[tauri-driver] ${d}`));
    tauriDriver.stderr.on('data', (d) => process.stderr.write(`[tauri-driver] ${d}`));

    // Give tauri-driver a moment to bind 127.0.0.1:4444 before WDIO tries
    // to connect.
    await new Promise((r) => setTimeout(r, 1000));
  },

  /** Reset the pad between specs so leftover button state doesn't bleed. */
  async beforeEach() {
    const { pad } = await import('./test/support/pad.js');
    await pad().reset();
  },

  afterSession() {
    tauriDriver?.kill();
  },

  async onComplete() {
    const { pad } = await import('./test/support/pad.js');
    try {
      pad().kill();
    } catch {
      /* pad may not have been initialised if onPrepare bailed */
    }
  },
};
