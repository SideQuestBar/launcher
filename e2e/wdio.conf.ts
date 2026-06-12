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

import { type ChildProcess, spawn, spawnSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, rmSync } from 'node:fs';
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
// `$CARGO_TARGET_DIR` is honoured so a containerised E2E run (see
// docs/testing-setup.md §1.6) can keep its glibc-specific build artifacts
// out of the host's target/ cache.
const cargoTargetDir = process.env.CARGO_TARGET_DIR ?? path.join(repoRoot, 'src-tauri', 'target');
const launcherBinary = path.join(cargoTargetDir, 'debug', 'sidequest-launcher');
const fixtureConfig = path.join(__dirname, 'fixtures', 'config.yaml');
const hermeticAppDataRoot = path.join(__dirname, '.e2e-appdata');

/**
 * Point the launcher under test at a fixture-seeded, throwaway XDG data dir
 * so specs run against a known game library instead of the developer's real
 * config. tauri-driver inherits this process's env and passes it to the
 * launcher (whose debug-build `./config.yaml` cwd-peek misses because the
 * worker cwd is `e2e/`). Reseeded per session for determinism. Set
 * E2E_USE_REAL_CONFIG=1 to opt out and test against your own setup.
 */
function seedHermeticAppData(): void {
  if (process.env.E2E_USE_REAL_CONFIG) return;
  const appDir = path.join(hermeticAppDataRoot, 'bar.side-quest.launcher');
  rmSync(hermeticAppDataRoot, { recursive: true, force: true });
  mkdirSync(appDir, { recursive: true });
  copyFileSync(fixtureConfig, path.join(appDir, 'config.yaml'));
  process.env.XDG_DATA_HOME = hermeticAppDataRoot;
}

let tauriDriver: ChildProcess | undefined;

/**
 * Locate the tauri-driver binary: `$TAURI_DRIVER` override first, then the
 * `cargo install` default, then `$PATH`. Failing with a pointer to the
 * setup doc beats node's bare `spawn ENOENT` stack trace.
 */
function resolveTauriDriver(): string {
  if (process.env.TAURI_DRIVER) return process.env.TAURI_DRIVER;
  const cargoDefault = path.join(homedir(), '.cargo', 'bin', 'tauri-driver');
  if (existsSync(cargoDefault)) return cargoDefault;
  if (spawnSync('tauri-driver', ['--version']).status === 0) return 'tauri-driver';
  throw new Error(
    'tauri-driver not found (checked $TAURI_DRIVER, ~/.cargo/bin/tauri-driver, and $PATH).\n' +
      'Install it with:  cargo install tauri-driver --locked\n' +
      'See docs/testing-setup.md for the full one-time E2E setup ' +
      '(WebKitWebDriver, uinput permissions, …).',
  );
}

/**
 * Locate WebKitWebDriver and produce the `--native-driver` args for
 * tauri-driver. tauri-driver only searches `$PATH`, but most distros that
 * aren't Debian-based ship the binary in a libexec dir (Arch:
 * /usr/lib/webkit2gtk-4.1/, Fedora: /usr/libexec/), so probe those too.
 * `$WEBKIT_WEBDRIVER` overrides everything.
 */
function resolveWebKitDriverArgs(): string[] {
  if (process.env.WEBKIT_WEBDRIVER) return ['--native-driver', process.env.WEBKIT_WEBDRIVER];
  if (spawnSync('which', ['WebKitWebDriver']).status === 0) return []; // on PATH - tauri-driver finds it
  const candidates = [
    '/usr/lib/webkit2gtk-4.1/WebKitWebDriver',
    '/usr/lib64/webkit2gtk-4.1/WebKitWebDriver',
    '/usr/libexec/webkit2gtk-4.1/WebKitWebDriver',
    '/usr/libexec/WebKitWebDriver',
    '/usr/lib/x86_64-linux-gnu/webkit2gtk-4.1/WebKitWebDriver',
  ];
  const found = candidates.find((p) => existsSync(p));
  if (found) return ['--native-driver', found];
  throw new Error(
    'WebKitWebDriver not found (checked $WEBKIT_WEBDRIVER, $PATH, and the usual libexec dirs).\n' +
      'Debian/Ubuntu: install the webkit2gtk-driver package.\n' +
      'Arch: not packaged at all (webkit is built without WebDriver) - run the E2E\n' +
      'suite from a Debian-based container instead; see docs/testing-setup.md.\n' +
      'Elsewhere: set $WEBKIT_WEBDRIVER to the full binary path.',
  );
}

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

  /** Ensure the prerequisites exist before any worker starts. */
  onPrepare(_, capabilities) {
    if (!Array.isArray(capabilities) || capabilities.length === 0) {
      throw new Error('no capabilities defined');
    }
    // Resolve tauri-driver up front. wdio catches and merely LOGS hook
    // errors (both here and in beforeSession) and then starts the workers
    // anyway, burying the real problem under ECONNREFUSED retries against
    // the driver that never started. A missing prerequisite is not
    // recoverable - print the message and hard-exit.
    try {
      resolveTauriDriver();
      resolveWebKitDriverArgs();
    } catch (e) {
      console.error(`\n[wdio] ${e instanceof Error ? e.message : e}\n`);
      process.exit(1);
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
    seedHermeticAppData();

    const pad = new Pad(padScript);
    await pad.waitReady();
    setPad(pad);

    const driverBinary = resolveTauriDriver();
    const driver = spawn(driverBinary, resolveWebKitDriverArgs(), {
      stdio: ['ignore', 'pipe', 'pipe'],
    });
    driver.on('error', (e) => {
      console.error(`[wdio] failed to start tauri-driver (${driverBinary}): ${e.message}`);
    });
    driver.stdout.on('data', (d) => process.stdout.write(`[tauri-driver] ${d}`));
    driver.stderr.on('data', (d) => process.stderr.write(`[tauri-driver] ${d}`));
    tauriDriver = driver;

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
