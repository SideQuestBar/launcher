// SPDX-License-Identifier: GPL-3.0-or-later
// Compiles side-launcher-cli into standalone executables (Bun runtime included) for
// every platform developers hand us packages from. Cross-compiling fetches
// the matching Bun binary on first use, so the first build needs network.
//
//   bun run build            # all targets into dist/
//   bun run build linux-x64  # one target

import fs from 'node:fs';
import path from 'node:path';
import pkg from './package.json';

const ALL_TARGETS = ['linux-x64', 'linux-arm64', 'windows-x64'] as const;
type Target = (typeof ALL_TARGETS)[number];

const requested = Bun.argv.slice(2);
const targets = (requested.length > 0 ? requested : [...ALL_TARGETS]) as Target[];
for (const t of targets) {
  if (!ALL_TARGETS.includes(t)) {
    console.error(`unknown target '${t}' - pick from ${ALL_TARGETS.join(', ')}`);
    process.exit(2);
  }
}

// `aot` compiles to machine code (a smaller binary that starts twice as fast)
// but only for the platform the build runs on; other targets are only trimmed.
const host = `${process.platform === 'win32' ? 'windows' : process.platform}-${process.arch}`;

const dist = path.join(import.meta.dir, 'dist');
fs.mkdirSync(dist, { recursive: true });

for (const target of targets) {
  const outfile = path.join(dist, `side-launcher-cli-${pkg.version}-${target}`);
  const result = await Bun.build({
    entrypoints: [path.join(import.meta.dir, 'src/main.ts')],
    minify: true,
    compile: {
      target: `bun-${target}`,
      outfile,
      aot: target === host,
      trim: true,
      // Off with `aot` anyway; a studio's .env or bunfig.toml is none of our business.
      autoloadDotenv: false,
      autoloadBunfig: false,
      windows: { title: 'side-launcher-cli', description: pkg.description, hideConsole: false },
    },
  });
  if (!result.success) {
    for (const log of result.logs) console.error(log);
    process.exit(1);
  }
  for (const out of result.outputs) {
    console.log(
      `${target.padEnd(12)} ${out.path} (${(fs.statSync(out.path).size / 1024 / 1024).toFixed(1)} MiB)`,
    );
  }
}
