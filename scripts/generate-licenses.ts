#!/usr/bin/env bun
// SPDX-License-Identifier: GPL-3.0-or-later
import { $ } from 'bun';

const pkg = await Bun.file('package.json').json();
const version: string = pkg.version;

// --- JS licenses ---

interface JsDep {
  name: string;
  version: string;
  license: string;
  url: string;
}

async function collectTransitiveDeps(
  name: string,
  visited: Set<string>,
): Promise<void> {
  if (visited.has(name)) return;
  visited.add(name);
  const file = Bun.file(`node_modules/${name}/package.json`);
  if (!(await file.exists())) return;
  const p = await file.json();
  await Promise.all(
    Object.keys(p.dependencies ?? {}).map((dep) =>
      collectTransitiveDeps(dep, visited),
    ),
  );
}

async function readNpmLicense(name: string): Promise<JsDep | null> {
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
  Object.keys(pkg.dependencies ?? {}).map((name) =>
    collectTransitiveDeps(name, prodDepNames),
  ),
);

const jsDeps: JsDep[] = (
  await Promise.all([...prodDepNames].map(readNpmLicense))
)
  .filter((d): d is JsDep => d !== null)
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

const cargoMeta: CargoMetadata =
  await $`cargo metadata --format-version 1 --manifest-path src-tauri/Cargo.toml`.json();

const workspaceIds = new Set(cargoMeta.workspace_members);
const rustDeps = cargoMeta.packages
  .filter((p) => !workspaceIds.has(p.id))
  .map((p) => ({
    name: p.name,
    version: p.version,
    license: p.license ?? 'Unknown',
    url: p.repository ?? '',
  }))
  .sort((a, b) => a.name.localeCompare(b.name));

// --- Markdown ---

function row(name: string, version: string, license: string, url: string): string {
  const nameCell = url ? `[${name}](${url})` : name;
  return `| ${nameCell} | ${version} | ${license} |`;
}

const md = `# Third-Party Licenses

## JavaScript / TypeScript

| Package | Version | License |
|---|---|---|
${jsDeps.map((d) => row(d.name, d.version, d.license, d.url)).join('\n')}

---

## Rust / Cargo

| Crate | Version | License |
|---|---|---|
${rustDeps.map((d) => row(d.name, d.version, d.license, d.url)).join('\n')}
`;

await Bun.write('src-tauri/licenses.md', md);
console.log(
  `Generated src-tauri/licenses.md — ${jsDeps.length} JS deps, ${rustDeps.length} Rust crates`,
);
