// SPDX-License-Identifier: GPL-3.0-or-later
// The npm half of generate-licenses.ts: name, version and license of every
// package the launcher's page is built from.

import fs from 'node:fs';
import path from 'node:path';

export interface Dependency {
  name: string;
  version: string;
  license: string;
  url: string;
}

interface Manifest {
  version?: string;
  license?: string | { type?: string };
  homepage?: string;
  repository?: string | { url?: string };
  dependencies?: Record<string, string>;
}

function readManifest(dir: string): Manifest {
  return JSON.parse(fs.readFileSync(path.join(dir, 'package.json'), 'utf8')) as Manifest;
}

/**
 * The real folder of `name` as the package in `from` imports it. Bun's
 * isolated installs only link direct dependencies into the top
 * `node_modules`; the others are next to the package that needs them.
 */
function resolvePackage(name: string, from: string): string {
  for (let dir = from; ; dir = path.dirname(dir)) {
    const found = path.join(dir, 'node_modules', name);
    if (fs.existsSync(path.join(found, 'package.json'))) return fs.realpathSync(found);
    if (path.dirname(dir) === dir)
      throw new Error(`${name}, which ${from} needs, is not installed`);
  }
}

function describePackage(name: string, manifest: Manifest): Dependency {
  const { license, homepage, repository } = manifest;
  const url = homepage ?? (typeof repository === 'object' ? repository.url : repository) ?? '';
  return {
    name,
    version: manifest.version ?? '?',
    license: (typeof license === 'object' ? license?.type : license) ?? 'Unknown',
    url: url
      .replace(/^git\+https/, 'https')
      .replace(/^git\+/, '')
      .replace(/\.git$/, ''),
  };
}

/** What the package.json in `root` depends on, and what that depends on, by name. */
export function npmDependencies(root: string): Dependency[] {
  const packages = new Map<string, Dependency>();
  const visit = (dir: string, manifest: Manifest) => {
    for (const name of Object.keys(manifest.dependencies ?? {})) {
      const found = resolvePackage(name, dir);
      if (packages.has(found)) continue;
      const dependency = readManifest(found);
      packages.set(found, describePackage(name, dependency));
      visit(found, dependency);
    }
  };
  visit(root, readManifest(root));
  return [...packages.values()].sort((a, b) => a.name.localeCompare(b.name));
}
