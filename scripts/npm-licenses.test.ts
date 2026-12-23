// @vitest-environment node
// SPDX-License-Identifier: GPL-3.0-or-later
// The npm half of the license list, on a `node_modules` as Bun installs it:
// direct dependencies are links into `.bun/`, everything else is only there.

import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { npmDependencies } from './npm-licenses';

describe('npmDependencies', () => {
  let root: string;

  const write = (dir: string, manifest: object) => {
    fs.mkdirSync(path.join(root, dir), { recursive: true });
    fs.writeFileSync(path.join(root, dir, 'package.json'), JSON.stringify(manifest));
  };
  const link = (from: string, to: string) => {
    const at = path.join(root, from);
    fs.mkdirSync(path.dirname(at), { recursive: true });
    fs.symlinkSync(path.relative(path.dirname(at), path.join(root, to)), at);
  };
  /** Installs `name@version` with links to `dependencies` (name to version) next to it. */
  const install = (name: string, version: string, dependencies: Record<string, string>) => {
    const store = (n: string, v: string) => `node_modules/.bun/${n.replace('/', '+')}@${v}`;
    write(`${store(name, version)}/node_modules/${name}`, {
      name,
      version,
      license: 'MIT',
      homepage: `https://${name.replace(/\W/g, '')}.invalid`,
      dependencies,
    });
    for (const [n, v] of Object.entries(dependencies))
      link(`${store(name, version)}/node_modules/${n}`, `${store(n, v)}/node_modules/${n}`);
    return `${store(name, version)}/node_modules/${name}`;
  };
  const list = () => npmDependencies(root).map((d) => `${d.name}@${d.version}`);

  beforeEach(() => {
    root = fs.mkdtempSync(path.join(os.tmpdir(), 'side-launcher-licenses-'));
  });

  afterEach(() => {
    fs.rmSync(root, { recursive: true, force: true });
  });

  it('lists what the dependencies depend on, in every version that is installed', () => {
    write('.', { dependencies: { '@ui/solid': '*', flat: '*' }, devDependencies: { tool: '*' } });
    link(
      'node_modules/@ui/solid',
      install('@ui/solid', '5.0.0', { '@ui/core': '1.0.0', css: '3.1.0' }),
    );
    link('node_modules/tool', install('tool', '9.0.0', {}));
    // Back to where it came from: that must end.
    install('@ui/core', '1.0.0', { css: '3.2.0', '@ui/solid': '5.0.0' });
    install('css', '3.1.0', {});
    install('css', '3.2.0', {});
    // As npm installs it, or a package in a folder of its own.
    write('node_modules/flat', { name: 'flat', version: '1.0.0', dependencies: { nested: '*' } });
    write('node_modules/flat/node_modules/nested', { name: 'nested', version: '2.0.0' });

    expect(list().sort()).toEqual([
      '@ui/core@1.0.0',
      '@ui/solid@5.0.0',
      'css@3.1.0',
      'css@3.2.0',
      'flat@1.0.0',
      'nested@2.0.0',
    ]);
  });

  it('reads license and link in the forms package.json has them', () => {
    write('.', { dependencies: { a: '*', b: '*', c: '*' } });
    const repository = { type: 'git', url: 'git+https://git.invalid/a.git' };
    write('node_modules/a', { name: 'a', version: '1.0.0', license: 'ISC', repository });
    write('node_modules/b', {
      name: 'b',
      version: '1.0.0',
      license: { type: 'BSD' },
      homepage: 'h',
    });
    write('node_modules/c', { name: 'c' });
    expect(npmDependencies(root)).toEqual([
      { name: 'a', version: '1.0.0', license: 'ISC', url: 'https://git.invalid/a' },
      { name: 'b', version: '1.0.0', license: 'BSD', url: 'h' },
      { name: 'c', version: '?', license: 'Unknown', url: '' },
    ]);
  });

  it('fails on a dependency that is not installed instead of leaving it out', () => {
    write('.', { dependencies: { a: '*' } });
    link('node_modules/a', install('a', '1.0.0', { gone: '1.0.0' }));
    expect(() => npmDependencies(root)).toThrow(/^gone, which .* needs, is not installed$/);
  });
});
