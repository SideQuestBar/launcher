// SPDX-License-Identifier: GPL-3.0-or-later
// Package validator (mirrors src-tauri/src/games.rs).

import { afterEach, beforeEach, describe, expect, it } from 'bun:test';
import fs from 'node:fs';
import path from 'node:path';
import {
  canonicalControllerKey,
  helpImageRefs,
  isKnownCountry,
  isPackageRelative,
  isValidGameId,
  numberedImages,
  validatePackage,
} from '../src/lib/package';
import { MINIMAL, makePackage, tempDir, touch } from './helpers';

let root: string;

beforeEach(() => {
  root = tempDir();
});

afterEach(() => {
  fs.rmSync(root, { recursive: true, force: true });
});

const check = (dir: string, id?: string) => validatePackage(dir, id);

/** The report on a package with exactly this manifest. */
const checkText = (manifest: string | Uint8Array) =>
  check(path.dirname(touch(path.join(root, 'text'), 'manifest.yaml', manifest)));

/** A valid manifest as text, with room for more lines. */
const manifest = (fields = '', option = '') => `title: Celeste
developer: Maddy
players: 1
releaseDate: 2018
${fields}launchers:
  - type: executable
    path: celeste
${option}`;

describe('validatePackage', () => {
  it('accepts a minimal manifest, coercing numeric players / releaseDate', () => {
    const report = check(makePackage(root, 'celeste', MINIMAL));
    expect(report.errors).toEqual([]);
    expect(report.warnings).toEqual([expect.stringContaining('cover')]);
  });

  it('reads real YAML, not just JSON', () => {
    const dir = path.join(root, 'yaml');
    fs.mkdirSync(dir);
    fs.writeFileSync(
      path.join(dir, 'manifest.yaml'),
      'title: Celeste\ndeveloper: Maddy\nplayers: 1\nreleaseDate: 2018\nlaunchers:\n  - type: steam\n    appId: 504230\n',
    );
    expect(check(dir).errors).toEqual([]);
    fs.writeFileSync(path.join(dir, 'manifest.yaml'), 'title: [unclosed\n');
    expect(check(dir).errors[0]).toContain('not valid YAML');
  });

  it('reads manifest.yaml and help.md only from inside the package, up to 1 MiB', () => {
    const outside = makePackage(tempDir(), 'other', MINIMAL);
    try {
      const secret = path.join(outside, 'manifest.yaml');
      const help = makePackage(root, 'help', MINIMAL);
      fs.symlinkSync(secret, path.join(help, 'help.md'));
      expect(check(help)).toMatchObject({ errors: [], inventory: { helpMd: false } });
      expect(check(help).warnings).toContainEqual(
        expect.stringMatching(/^cannot read help.md: .*outside the package/),
      );

      const manifest = path.join(root, 'manifest');
      fs.mkdirSync(manifest);
      fs.symlinkSync(secret, path.join(manifest, 'manifest.yaml'));
      expect(check(manifest).errors).toEqual([
        expect.stringMatching(/^cannot read manifest.yaml: .*outside the package/),
      ]);
    } finally {
      fs.rmSync(path.dirname(outside), { recursive: true, force: true });
    }

    const big = makePackage(root, 'big', MINIMAL);
    fs.writeFileSync(path.join(big, 'help.md'), 'x'.repeat(1024 * 1024 + 1));
    expect(check(big).warnings).toContainEqual(
      expect.stringMatching(/^cannot read help.md: larger than/),
    );
    fs.appendFileSync(path.join(big, 'manifest.yaml'), `# ${'x'.repeat(1024 * 1024)}`);
    expect(check(big).errors).toEqual([
      expect.stringMatching(/^cannot read manifest.yaml: larger than/),
    ]);
  });

  it('rejects aliases that stand for more than the launcher reads', () => {
    const dir = makePackage(root, 'aliases', MINIMAL);
    const extra = (items: string, repeats: number) =>
      fs.writeFileSync(
        path.join(dir, 'manifest.yaml'),
        `${Bun.YAML.stringify(MINIMAL, null, 2)}\nextra:\n  - &a [${items}]\n${'  - *a\n'.repeat(repeats)}`,
      );
    extra('1', 10);
    expect(check(dir).errors).toEqual([]);
    extra(Array(1000).fill('one').join(', '), 1000);
    expect(check(dir).errors).toEqual([expect.stringContaining('aliases')]);
    extra('1, *a', 1);
    expect(check(dir).errors).toEqual([expect.stringContaining('aliases')]);
  });

  it('rejects missing required fields and an empty launcher list', () => {
    const { developer: _, ...noDeveloper } = MINIMAL;
    expect(check(makePackage(root, 'a', noDeveloper)).errors).toEqual([
      "missing required field 'developer'",
    ]);
    expect(check(makePackage(root, 'b', { ...MINIMAL, launchers: [] })).errors[0]).toContain(
      'at least one',
    );
    const { launchers: __, ...noLaunchers } = MINIMAL;
    expect(check(makePackage(root, 'c', noLaunchers)).errors).toEqual([
      "missing required field 'launchers'",
    ]);
  });

  it('accepts the singular `launcher` alias but not both keys', () => {
    const { launchers, ...rest } = MINIMAL;
    expect(check(makePackage(root, 'a', { ...rest, launcher: launchers })).errors).toEqual([]);
    expect(check(makePackage(root, 'b', { ...MINIMAL, launcher: launchers })).errors[0]).toContain(
      'not both',
    );
  });

  it('rejects unknown launcher types and missing type-specific fields', () => {
    const bogus = check(makePackage(root, 'a', { ...MINIMAL, launchers: [{ type: 'bogus' }] }));
    expect(bogus.errors[0]).toContain('type must be one of');
    const noIso = check(makePackage(root, 'b', { ...MINIMAL, launchers: [{ type: 'pcsx2' }] }));
    expect(noIso.errors).toEqual(["launchers[1] (pcsx2) needs 'isoPath'"]);
  });

  it('takes a leaderboard id on any launch option, warning about a malformed one', () => {
    const board = (leaderboard: unknown) =>
      check(
        makePackage(root, `lb-${String(leaderboard).length}`, {
          ...MINIMAL,
          launchers: [{ type: 'steam', appId: 1, leaderboard }],
        }),
      );
    const ok = board('3f2b8c1e-0d4a-4b7e-9f00-123456789abc');
    expect(ok.errors).toEqual([]);
    expect(ok.warnings.join('\n')).not.toContain('leaderboard');
    for (const bad of ['../x', 12, 'a'.repeat(65)]) {
      const report = board(bad);
      expect(report.errors).toEqual([]);
      expect(report.warnings).toContainEqual(expect.stringContaining('launchers[1].leaderboard'));
    }
  });

  it('takes an id on any launch option, warning about a malformed or repeated one', () => {
    const report = check(
      makePackage(root, 'ids', {
        ...MINIMAL,
        launchers: [
          { type: 'steam', appId: 1, id: 'shared-save', label: 'A', description: 'a' },
          { type: 'steam', appId: 2, id: 'shared-save', label: 'B', description: 'b' },
          { type: 'steam', appId: 3, id: 'Not An Id', label: 'C', description: 'c' },
          { type: 'personal-save', id: 'my-saves', label: 'D', description: 'd' },
        ],
      }),
    );
    expect(report.errors).toEqual([]);
    expect(report.warnings).toContainEqual(expect.stringContaining('launchers[2].id'));
    expect(report.warnings).toContainEqual(expect.stringContaining('launchers[3].id'));
    expect(report.warnings.join('\n')).not.toMatch(/launchers\[[14]\]\.id/);
    expect(report.warnings.join('\n')).not.toContain("'id' is not used");
  });

  it('takes restartable on any launch option, warning about a wrong one', () => {
    const report = check(
      makePackage(root, 'restartable', {
        ...MINIMAL,
        launchers: [
          { type: 'steam', appId: 1, restartable: true, label: 'A', description: 'a' },
          { type: 'steam', appId: 2, restartable: 'often', label: 'B', description: 'b' },
          { type: 'personal-save', restartable: false, label: 'C', description: 'c' },
        ],
      }),
    );
    expect(report.errors).toEqual([]);
    expect(report.warnings.filter((w) => w.includes('restartable'))).toEqual([
      'launchers[2].restartable must be true or false - ignored',
    ]);
  });

  it('takes signIn on any launch option, warning about a wrong one', () => {
    let n = 0;
    const option = (extra: Record<string, unknown>) =>
      check(
        makePackage(root, `si-${n++}`, {
          ...MINIMAL,
          launchers: [{ type: 'steam', appId: 1, ...extra }],
        }),
      );
    for (const signIn of ['required', 'suggested', 'optional']) {
      const ok = option({ signIn });
      expect(ok.errors).toEqual([]);
      expect(ok.warnings.join('\n')).not.toContain('signIn');
    }
    expect(
      option({ leaderboard: 'board-1', signIn: 'required' }).warnings.join('\n'),
    ).not.toContain('signIn');
    expect(option({ signIn: 'always' }).warnings).toContainEqual(
      expect.stringContaining('launchers[1].signIn must be one of'),
    );
    expect(option({ leaderboard: 'board-1', signIn: 'optional' }).warnings).toContainEqual(
      expect.stringContaining("'signIn: optional' doesn't go with a 'leaderboard'"),
    );
  });

  it('takes launch parameters on a Steam option', () => {
    const steam = (args: unknown) =>
      check(
        makePackage(root, `s${String(args).length}`, {
          ...MINIMAL,
          launchers: [{ type: 'steam', appId: 504230, args }],
        }),
      );
    const ok = steam(['-novid', '-windowed']);
    expect(ok.errors).toEqual([]);
    expect(ok.warnings.filter((w) => w.includes('args'))).toEqual([]);
    expect(steam('-novid').errors).toEqual(['launchers[1].args must be a list of strings']);
  });

  it('rejects wrongly typed fields the launcher could not parse', () => {
    const report = check(
      makePackage(root, 'a', { ...MINIMAL, title: 1942, tags: 'Action', country: [1] }),
    );
    expect(report.errors).toEqual(
      expect.arrayContaining([
        "'title' must be a string",
        "'tags' must be a list of strings",
        "'country' must be a string or a list of strings",
      ]),
    );
  });

  it('refuses text the launcher cannot read', () => {
    expect(checkText(manifest()).errors).toEqual([]);
    expect(checkText(Buffer.from(manifest('# déjà vu\n'), 'latin1')).errors).toEqual([
      expect.stringContaining('UTF-8'),
    ]);
    expect(checkText(`\ufeff${manifest()}`).errors).toEqual([
      expect.stringContaining('byte order mark'),
    ]);
    for (const [char, code] of [
      ['\u000b', 'U\\+000B'],
      ['\u007f', 'U\\+007F'],
      ['\u2028', 'U\\+2028'],
    ])
      expect(checkText(manifest(`publisher: Co${char}op\n`)).errors).toEqual([
        expect.stringMatching(`line 5 holds an invisible character .${code}`),
      ]);
    // An odd line break does no harm where a line may end.
    for (const fine of ['tags: [Pokémon, 日本, 🎉]\r\n', 'publisher: Co\u2028\n', '# note\u0085\n'])
      expect(checkText(manifest(fine)).errors).toEqual([]);
  });

  it('refuses a key given twice, wherever it is', () => {
    const twice = (key: string, where = '') => [`${where}'${key}' is given twice`];
    expect(checkText(manifest('title: Again\n')).errors).toEqual(twice('title'));
    expect(checkText(manifest('', '    path: other\n')).errors).toEqual(
      twice('path', 'launchers[1]: '),
    );
    expect(checkText(manifest('controllerLayout: {a: Jump, "a": Run}\n')).errors).toEqual(
      twice('a', 'controllerLayout: '),
    );
    expect(checkText('{"title":"T","title":"U"}').errors).toContain(twice('title')[0]);
  });

  it('refuses a key that is not text', () => {
    for (const key of ['1', '1.5', 'true', '~'])
      expect(checkText(manifest(`controllerLayout:\n  a: Jump\n  ${key}: Run\n`)).errors).toEqual([
        `controllerLayout: the key ${key} must be text - put it in quotes`,
      ]);
    const fine = 'controllerLayout:\n  "1": Run\n  y: Jump\n  2nd: Run\n';
    expect(checkText(manifest(fine)).errors).toEqual([]);
  });

  it('does not take keys over from `<<`: the launcher ignores it', () => {
    const report =
      checkText(`${manifest().replace('  - type', '  - &first\n    type')}  - <<: *first
    label: Again
`);
    expect(report.errors).toEqual([expect.stringContaining('launchers[2].type must be one of')]);
  });

  it('is not misled by texts that look like keys', () => {
    const report = checkText(
      manifest(
        [
          'description: |',
          '  jump: A',
          '  jump: B',
          '  1: C, 1: D',
          'tags: ["a, b: c", \'{x: 1, x: 2}\']  # tags: none, tags: none',
          'controllerLayout:',
          '  a: "Jump, jump: twice"',
          '  dpad: Move # a: b',
          '',
        ].join('\n'),
      ),
    );
    expect(report.errors).toEqual([]);
    expect(report.inventory.controllerKeys).toEqual(['a', 'dpad']);
  });

  it('refuses fields left blank where the launcher needs a value', () => {
    expect(checkText(manifest('country:\n')).errors).toEqual([
      "'country' has no value - remove it or give it one",
    ]);
    expect(checkText(manifest('', '    args:\n')).errors).toEqual([
      'launchers[1].args has no value - remove it or give it one',
    ]);
    const proton = manifest().replace('executable', 'proton').replace('path:', 'exe:');
    expect(checkText(`${proton}    extraEnv:\n`).errors).toEqual([
      'launchers[1].extraEnv has no value - remove it or give it one',
    ]);
    // These the launcher takes as absent.
    const blank = 'publisher:\ntags:\nqrUrl:\ndescription:\ncontrollerLayout:\nsaves:\n';
    expect(checkText(manifest(blank, '    label:\n    workingDir:\n')).errors).toEqual([]);
  });

  it('refuses the package folder itself as a preset', () => {
    const disc = manifest().replace('executable', 'pcsx2').replace('path:', 'isoPath:');
    for (const folder of ['.', './', './/.'])
      expect(checkText(`${disc}    memoryCards: ${folder}\n`).errors).toEqual([
        expect.stringContaining(`'memoryCards: ${folder}' must be a folder inside the package`),
      ]);
    // The platform names a preset with `/` whichever way it is written.
    for (const folder of ['.', './', 'a\\..\\b', '\\saves'])
      expect(checkText(manifest('', `    preset: ${folder}\n`)).errors).toEqual([
        expect.stringContaining(`'preset: ${folder}' must be a folder inside the package`),
      ]);
    for (const folder of ['./saves//all/', '""', '" "'])
      expect(checkText(manifest('', `    preset: ${folder}\n`)).errors).toEqual([]);
  });

  it('checks the fields of a personal-save option that it does not use', () => {
    const report = check(
      makePackage(root, 'p', {
        ...MINIMAL,
        launchers: [
          { type: 'pcsx2', isoPath: 'a.iso' },
          { type: 'personal-save', save: 5 },
        ],
      }),
    );
    expect(report.errors).toEqual(['launchers[2].save must be a string']);
  });

  it('warns about a link too long for a QR code', () => {
    const qrUrl = `https://x.invalid/${'游'.repeat(1000)}`;
    const report = check(makePackage(root, 'qr', { ...MINIMAL, qrUrl }));
    expect(report.errors).toEqual([]);
    expect(report.warnings).toContain(
      "'qrUrl' is too long for a QR code (at most 2,953 bytes) - it isn't shown",
    );
  });

  it('warns about unknown keys and non-ISO country codes', () => {
    const report = check(
      makePackage(root, 'a', {
        ...MINIMAL,
        relaseDate: 2019,
        country: ['HU', 'Hungary', 'UK', 'sct'],
      }),
    );
    expect(report.errors).toEqual([]);
    expect(report.warnings).toEqual(
      expect.arrayContaining([
        "unknown manifest key 'relaseDate' (ignored)",
        expect.stringContaining("country 'Hungary'"),
        expect.stringContaining("country 'UK'"),
      ]),
    );
    expect(report.warnings.some((w) => w.includes("'sct'"))).toBe(false);
    expect(report.warnings.some((w) => w.includes("'HU'"))).toBe(false);
  });

  it('rejects an invalid folder name', () => {
    expect(check(makePackage(root, 'bad name', MINIMAL)).errors[0]).toContain('invalid game id');
    expect(check(makePackage(root, 'ok', MINIMAL), '-nope').errors[0]).toContain('invalid game id');
  });

  it('only finds artwork by its lower-case names, like the launcher', () => {
    const dir = makePackage(root, 'mixed', MINIMAL);
    touch(dir, 'Cover.JPG');
    touch(dir, 'Screenshots/1.jpg');
    touch(dir, 'screenshots/2.PNG');
    const report = check(dir);
    expect(report.inventory.cover).toBeUndefined();
    expect(report.inventory.screenshots).toEqual([]);
    expect(report.warnings).toEqual(
      expect.arrayContaining([
        "'Cover.JPG' is not used: the launcher only looks for 'cover.jpg' (lower-case)",
        "'Screenshots' is not used: the launcher only looks for 'screenshots' (lower-case)",
      ]),
    );
  });

  it('inventories conventionally named assets', () => {
    const dir = makePackage(root, 'g', {
      ...MINIMAL,
      launchers: [
        { label: 'Story', description: 'Campaign', type: 'executable', path: 'bin/game' },
        { type: 'executable', path: 'true' },
      ],
      controllerLayout: { a: 'Jump', Start: 'Pause', z: 'Nope', b: '' },
    });
    touch(dir, 'cover.jpg');
    touch(dir, 'background.png');
    touch(dir, 'screenshots/2.jpg');
    touch(dir, 'screenshots/10.jpg');
    touch(dir, 'screenshots/readme.txt');
    touch(dir, 'launch/1.jpg');
    touch(dir, 'launch/3.jpg');
    touch(dir, 'help.md', '# Rules');
    const report = check(dir);
    expect(report.errors).toEqual([]);
    expect(report.inventory).toMatchObject({
      cover: 'cover.jpg',
      background: 'background.png',
      screenshots: ['2.jpg', '10.jpg'],
      launchImages: ['1.jpg', undefined],
      helpMd: true,
      controllerKeys: ['a', 'menu'],
    });
    expect(report.warnings).toEqual(
      expect.arrayContaining([
        "unknown controllerLayout key 'z' (ignored)",
        expect.stringContaining('launch/3.jpg does not match'),
        'launch option 2 has no image (launch/2.jpg)',
        'launchers[2] has no \'label\' - shown as "Option 2"',
        "launchers[1]: path 'bin/game' not found inside the package",
      ]),
    );
  });

  it('rejects launch paths outside the package folder', () => {
    const report = check(
      makePackage(root, 'g', {
        ...MINIMAL,
        launchers: [
          { type: 'pcsx2', isoPath: '/media/games/disc.iso' },
          { type: 'duckstation', isoPath: '../other/disc.bin' },
          { type: 'proton', exe: '~/Games/Game.exe', prefix: '~/prefixes/g' },
          { type: 'executable', path: '/usr/bin/true' },
          { type: 'executable', path: 'retroarch', workingDir: '/tmp' },
        ],
      }),
    );
    expect(report.errors).toEqual([
      expect.stringContaining(
        "launchers[1]: 'isoPath: /media/games/disc.iso' must be a path inside",
      ),
      expect.stringContaining("launchers[2]: 'isoPath: ../other/disc.bin' must be a path inside"),
      expect.stringContaining("launchers[3]: 'exe: ~/Games/Game.exe' must be a path inside"),
      expect.stringContaining("launchers[4]: 'path: /usr/bin/true' must be a path inside"),
      expect.stringContaining("launchers[5]: 'workingDir: /tmp' must be a path inside"),
    ]);
  });

  it.skipIf(process.platform === 'win32')(
    'rejects a packaged file that symlinks out of the package',
    () => {
      const outside = tempDir();
      try {
        touch(outside, 'secret.iso');
        const dir = makePackage(root, 'g', {
          ...MINIMAL,
          launchers: [{ type: 'pcsx2', isoPath: 'disc.iso' }],
        });
        fs.symlinkSync(path.join(outside, 'secret.iso'), path.join(dir, 'disc.iso'));
        expect(check(dir).errors).toEqual([
          "launchers[1]: isoPath 'disc.iso' resolves outside the package folder",
        ]);
      } finally {
        fs.rmSync(outside, { recursive: true, force: true });
      }
    },
  );

  it('says that folders are separated by `/`, also on Windows', () => {
    const report = check(
      makePackage(root, 'win', {
        ...MINIMAL,
        launchers: [
          { type: 'proton', exe: 'bin\\Game.exe' },
          { type: 'executable', path: 'bin\\game' },
        ],
      }),
    );
    expect(report.errors).toEqual([]);
    for (const what of ["exe 'bin\\Game.exe'", "path 'bin\\game'"])
      expect(report.warnings).toContainEqual(
        expect.stringContaining(`${what} not found inside the package - write '/' between folders`),
      );
  });

  it('checks preset memory cards like the launcher', () => {
    const ps2 = (memoryCards: string) => ({
      ...MINIMAL,
      launchers: [{ type: 'pcsx2', isoPath: 'ico.iso', memoryCards }],
    });
    const dir = makePackage(root, 'ico', ps2('saves/complete'));
    touch(dir, 'ico.iso');
    expect(check(dir).warnings).toContainEqual(
      expect.stringContaining("memoryCards 'saves/complete' not found"),
    );
    fs.mkdirSync(path.join(dir, 'saves/complete'), { recursive: true });
    touch(dir, 'saves/complete/.hidden');
    expect(check(dir).warnings).toContainEqual(
      expect.stringContaining('holds no memory-card files'),
    );
    touch(dir, 'saves/complete/Mcd001.ps2');
    const report = check(dir);
    expect(report.errors).toEqual([]);
    expect(report.warnings.filter((w) => w.includes('memoryCards'))).toEqual([]);
    expect(check(makePackage(root, 'bad', ps2('../saves'))).errors).toContainEqual(
      expect.stringContaining("'memoryCards: ../saves' must be a path inside the package"),
    );
  });

  it('checks the save rules like the launcher', () => {
    const iso = { type: 'pcsx2', isoPath: 'x.iso' };
    const saves = (value: unknown, launchers: unknown[] = [iso]) =>
      check(
        makePackage(root, `s${Math.random().toString(36).slice(2)}`, {
          ...MINIMAL,
          launchers,
          saves: value,
        }),
      );
    const ok = saves({ folder: '{memoryCards}', files: ['Game.ps2', '!*.bak', '# note'] });
    expect(ok.warnings.filter((w) => w.startsWith('saves:'))).toEqual([]);
    expect(ok.inventory.saveFolder).toBe('{memoryCards}');
    for (const bad of [
      'yes',
      { folder: '../x', files: ['*'] },
      { folder: '/', files: ['*'] },
      { folder: '{cards}', files: ['*'] },
      { folder: '{prefix}/drive_c', files: ['*'] },
      { folder: '~/x', files: ['!a'] },
      { folder: '~/x', files: ['a\\\\b'] },
      { folder: '~/x', files: ['a/../b'] },
    ]) {
      const r = saves(bad);
      expect(r.errors).toEqual([]);
      expect(r.warnings.some((w) => w.startsWith('saves:'))).toBe(true);
      expect(r.inventory.saveFolder).toBeUndefined();
    }
    const both = saves({ folder: 'x', files: ['*'] }, [iso, { type: 'personal-save' }]);
    expect(both.warnings.some((w) => w.includes("'personal-save' launch option"))).toBe(true);
  });

  it('checks where launch options start', () => {
    const steam = { type: 'steam', label: 'x', description: 'x', appId: 1 };
    const saves = { folder: '~/x', files: ['Saves/'] };
    const dir = makePackage(root, 'starts', {
      ...MINIMAL,
      launchers: [
        { type: 'steam', appId: 1, save: 'own' },
        { ...steam, preset: 'saves/complete' },
        { ...steam, preset: 'saves/empty' },
        { ...steam, save: 'sideways' },
        { ...steam, preset: 'saves/complete', keepProgress: true },
        { ...steam, keepProgress: true },
        { ...steam, save: 'new', keepProgress: true },
        { ...steam, preset: 'saves/complete', keepProgress: 'often' },
        { ...steam, preset: 'saves/complete', keepProgress: false },
      ],
      saves,
    });
    fs.mkdirSync(path.join(dir, 'saves/complete/Saves'), { recursive: true });
    fs.writeFileSync(path.join(dir, 'saves/complete/Saves/1.sav'), 'x');
    const r = check(dir);
    expect(r.errors).toEqual([]);
    const about = (n: number) => r.warnings.filter((w) => w.startsWith(`launchers[${n}]`));
    expect([about(1), about(2)]).toEqual([[], []]);
    expect(about(3).join()).toContain('holds no file');
    expect(about(4).join()).toContain('sideways');
    expect([about(5), about(9)]).toEqual([[], []]);
    expect(about(6).join()).toContain("'keepProgress' is ignored without 'preset'");
    expect(about(7).join()).toContain("'keepProgress' is ignored without 'preset'");
    expect(about(8).join()).toContain("'keepProgress' must be true or false");

    const outside = check(
      makePackage(root, 'outside', {
        ...MINIMAL,
        launchers: [{ ...steam, preset: '../x' }],
        saves,
      }),
    );
    expect(outside.errors.join()).toContain('inside the package');
  });

  it.skipIf(process.platform === 'win32')(
    'looks into a preset folder without following links',
    () => {
      const option = { type: 'steam', label: 'x', description: 'x', appId: 1 };
      const dir = makePackage(root, 'links', {
        ...MINIMAL,
        launchers: ['loop', 'linked', 'outside'].map((preset) => ({ ...option, preset })),
        saves: { folder: '~/x', files: ['Saves/'] },
      });
      touch(dir, 'loop/Saves/1.sav');
      fs.symlinkSync('.', path.join(dir, 'loop/self'));
      touch(dir, 'linked/readme');
      fs.symlinkSync('../loop/Saves', path.join(dir, 'linked/Saves'));
      fs.symlinkSync(root, path.join(dir, 'outside'));
      const r = check(dir);
      expect(r.warnings.filter((w) => w.startsWith('launchers'))).toEqual([
        "launchers[2]: preset 'linked' holds no file the save rules include - the launcher refuses to start it",
      ]);
      expect(r.errors).toEqual([
        "launchers[3]: preset 'outside' resolves outside the package folder",
      ]);
    },
  );

  it('resolves personal-save like the launcher', () => {
    const personal = { type: 'personal-save', label: 'My saves', description: 'Yours.' };
    const ok = check(
      makePackage(root, 'ico', {
        ...MINIMAL,
        launchers: [
          { type: 'pcsx2', label: 'Play', description: 'Shared.', isoPath: 'ico.iso' },
          personal,
          { ...personal, isoPath: 'x.iso' },
        ],
      }),
    );
    expect(ok.errors).toEqual([]);
    expect(ok.warnings).toContainEqual(
      expect.stringContaining("launchers[3]: 'isoPath' is not used"),
    );
    expect(ok.warnings).toContainEqual(
      expect.stringContaining("launchers[3]: only one 'personal-save'"),
    );

    const noEmulator = check(
      makePackage(root, 'steam', {
        ...MINIMAL,
        launchers: [{ type: 'steam', label: 'Play', description: 'x', appId: 1 }, personal],
      }),
    );
    expect(noEmulator.errors).toEqual([]);
    expect(noEmulator.warnings).toContainEqual(expect.stringContaining("needs a 'pcsx2'"));

    const alone = check(makePackage(root, 'alone', { ...MINIMAL, launchers: [personal] }));
    expect(alone.errors).toEqual([
      "'launchers' must define at least one entry besides personal-save",
    ]);
  });

  it('warns about a help.md the launcher cannot read', () => {
    const dir = makePackage(root, 'latin1', MINIMAL);
    touch(dir, 'help.md', Buffer.from('# Contrôles\n', 'latin1'));
    const report = check(dir);
    expect(report.warnings).toContainEqual(expect.stringMatching(/cannot read help\.md.*UTF-8/));
    expect(report.inventory.helpMd).toBe(false);
  });

  it('warns about help.md images that will not be shown', () => {
    const dir = makePackage(root, 'g', MINIMAL);
    touch(dir, 'map.gif');
    touch(dir, 'help/controls.png');
    touch(
      dir,
      'help.md',
      [
        '![Map](map.gif)',
        '![Controls](help/controls.png)',
        '<img src="help/missing.svg" alt="x">',
        '![Remote](https://example.com/a.png)',
        '![Escape](../other/cover.png)',
        '![Text](notes.txt)',
      ].join('\n\n'),
    );
    const helpWarnings = check(dir).warnings.filter((w) => w.startsWith('help.md'));
    expect(helpWarnings).toEqual([
      expect.stringContaining("image 'https://example.com/a.png' is not shown"),
      expect.stringContaining("image '../other/cover.png' is not shown"),
      expect.stringContaining("image 'notes.txt' is not shown"),
      "help.md: image 'help/missing.svg' not found inside the package",
    ]);
  });

  it.skipIf(process.platform === 'win32')(
    'warns when a shipped executable lacks its exec bit',
    () => {
      const dir = makePackage(root, 'g', {
        ...MINIMAL,
        launchers: [{ type: 'executable', path: 'bin/game' }],
      });
      const exe = touch(dir, 'bin/game', '#!/bin/sh\n');
      fs.chmodSync(exe, 0o644);
      expect(check(dir).warnings).toEqual(
        expect.arrayContaining([expect.stringContaining('is not executable')]),
      );
      fs.chmodSync(exe, 0o755);
      expect(check(dir).warnings.some((w) => w.includes('not executable'))).toBe(false);
    },
  );
});

describe('helpers', () => {
  it('isPackageRelative matches the launcher rule', () => {
    for (const ok of ['game.iso', 'bin/game.x86_64', './run.sh', 'data/', 'file..name.iso'])
      expect(isPackageRelative(ok)).toBe(true);
    for (const bad of ['', ' ', '/abs', '~/x', '~', '..', 'a/../b', 'a/..'])
      expect(isPackageRelative(bad)).toBe(false);
  });

  it('helpImageRefs finds Markdown and HTML images', () => {
    expect(
      helpImageRefs(
        '![a](map.png) ![b](<help/my map.jpg> "title") [link](x.png)\n<img alt="c" src=\'d.svg\'><IMG SRC=e.gif>',
      ),
    ).toEqual(['map.png', 'help/my map.jpg', 'd.svg', 'e.gif']);
  });

  it('isValidGameId matches the launcher rule', () => {
    expect(isValidGameId('celeste')).toBe(true);
    expect(isValidGameId('Super_Game-2.0')).toBe(true);
    for (const bad of ['', '.hidden', '-dash', 'has space', 'ünïcode', 'a'.repeat(65)]) {
      expect(isValidGameId(bad)).toBe(false);
    }
  });

  it('isKnownCountry folds case and knows the UK nations', () => {
    expect(isKnownCountry('hu')).toBe(true);
    expect(isKnownCountry(' SCT ')).toBe(true);
    expect(isKnownCountry('UK')).toBe(false);
  });

  it('canonicalControllerKey folds case and aliases', () => {
    expect(canonicalControllerKey('A')).toBe('a');
    expect(canonicalControllerKey('leftstick')).toBe('leftStick');
    expect(canonicalControllerKey('start')).toBe('menu');
    expect(canonicalControllerKey('Back')).toBe('view');
    expect(canonicalControllerKey('l3')).toBe('leftStickPress');
    expect(canonicalControllerKey('z')).toBeUndefined();
  });

  it('numberedImages prefers .jpg over other extensions for the same number', () => {
    touch(root, 's/1.png');
    touch(root, 's/1.jpg');
    touch(root, 's/3.webp');
    expect([...numberedImages(path.join(root, 's'))]).toEqual([
      [1, '1.jpg'],
      [3, '3.webp'],
    ]);
  });
});
