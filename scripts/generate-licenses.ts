#!/usr/bin/env bun
// SPDX-License-Identifier: GPL-3.0-or-later
//
// Generates src-tauri/licenses.json from the project's JS dependency tree,
// Cargo metadata, and the hand-maintained asset credit list below.
//
// The frontend renders the JSON into a structured table at runtime so the
// table headers can be localised through the i18n dictionary instead of
// baked into a markdown file.
//
// Schema (src/types/index.ts::LicensesData):
//   {
//     generatedAt: string,        // ISO 8601 UTC
//     pkgVersion:  string,        // value of package.json::version at gen time
//     assets:      Asset[],       // { name, author, license, url }
//     js:          Dependency[],  // { name, version, license, url }
//     rust:        Dependency[],  // { name, version, license, url }
//   }
import { $ } from 'bun';

const pkg = await Bun.file('package.json').json();
const pkgVersion: string = pkg.version;

// --- JS licenses ---

interface Dependency {
  name: string;
  version: string;
  license: string;
  url: string;
}

async function collectTransitiveDeps(name: string, visited: Set<string>): Promise<void> {
  if (visited.has(name)) return;
  visited.add(name);
  const file = Bun.file(`node_modules/${name}/package.json`);
  if (!(await file.exists())) return;
  const p = await file.json();
  await Promise.all(
    Object.keys(p.dependencies ?? {}).map((dep) => collectTransitiveDeps(dep, visited)),
  );
}

async function readNpmLicense(name: string): Promise<Dependency | null> {
  const file = Bun.file(`node_modules/${name}/package.json`);
  if (!(await file.exists())) return null;
  const p = await file.json();
  const license =
    typeof p.license === 'string'
      ? p.license
      : typeof p.license === 'object' && p.license !== null
        ? (p.license.type ?? 'Unknown')
        : 'Unknown';
  let url: string = p.homepage ?? p.repository?.url ?? p.repository ?? '';
  if (typeof url !== 'string') url = '';
  url = url
    .replace(/^git\+https/, 'https')
    .replace(/^git\+/, '')
    .replace(/\.git$/, '');
  return { name, version: p.version ?? '?', license, url };
}

const prodDepNames = new Set<string>();
await Promise.all(
  Object.keys(pkg.dependencies ?? {}).map((name) => collectTransitiveDeps(name, prodDepNames)),
);

const jsDeps: Dependency[] = (await Promise.all([...prodDepNames].map(readNpmLicense)))
  .filter((d): d is Dependency => d !== null)
  .sort((a, b) => a.name.localeCompare(b.name));

// --- Rust licenses ---

interface CargoPackage {
  id: string;
  name: string;
  version: string;
  license: string | null;
  repository: string | null;
}

interface CargoMetadata {
  packages: CargoPackage[];
  workspace_members: string[];
}

// `cargo metadata` is invoked at install time via the `prepare` lifecycle
// hook. We tolerate a missing cargo (frontend-only contributor, CI matrix
// step that doesn't need the backend) by emitting `rust: []` and a warning
// - the Rust build itself obviously still needs cargo, so anyone actually
// building the binary will see the empty rust array regenerated correctly.
let rustDeps: Dependency[] = [];
try {
  const cargoMeta: CargoMetadata =
    await $`cargo metadata --format-version 1 --manifest-path src-tauri/Cargo.toml`
      .quiet()
      .json();
  const workspaceIds = new Set(cargoMeta.workspace_members);
  rustDeps = cargoMeta.packages
    .filter((p) => !workspaceIds.has(p.id))
    .map((p) => ({
      name: p.name,
      version: p.version,
      license: p.license ?? 'Unknown',
      url: p.repository ?? '',
    }))
    .sort((a, b) => a.name.localeCompare(b.name));
} catch (e) {
  console.warn(
    `Skipping Rust license collection: ${e instanceof Error ? e.message : String(e)}\n` +
      '  (cargo not installed, or src-tauri/Cargo.toml unreadable - `rust` field will be empty).',
  );
}

// --- Assets ---
// Hand-maintained list of bundled art assets that aren't picked up by
// package manifests or `cargo metadata`. Add a row here when shipping a
// new asset whose license requires attribution.

interface Asset {
  name: string;
  author: string;
  license: string;
  url: string;
}

const assets: Asset[] = [
  {
    name: 'Maxwell the Cat (Dingus)',
    author: 'alwayshasbean',
    license: 'CC Attribution',
    url: 'https://sketchfab.com/3d-models/maxwell-the-cat-dingus-2ca7f3c1957847d6a145fc35de9046b0',
  },
  {
    name: 'Input Prompts',
    author: 'Kenney',
    license: 'CC0',
    url: 'https://kenney.nl/assets/input-prompts',
  },
];

// --- Emit ---

const payload = {
  generatedAt: new Date().toISOString(),
  pkgVersion,
  assets,
  js: jsDeps,
  rust: rustDeps,
};

await Bun.write('src-tauri/licenses.json', `${JSON.stringify(payload, null, 2)}\n`);
console.log(
  `Generated src-tauri/licenses.json - ${jsDeps.length} JS deps, ${rustDeps.length} Rust crates, ${assets.length} assets`,
);
