// SPDX-License-Identifier: GPL-3.0-or-later
// Text-level config.yaml edits used to file a game under a category
// without losing the operator's comments.

import { describe, expect, it } from 'bun:test';
import { addGameToCategory, listCategories, slugify } from '../src/lib/config-categories';

const BLOCK = `ui:
  language: en   # keep me

# Categories
categories:
  - id: halloween
    label: Halloween
    games:
      - buckshot-roulette
      - machine-party

  - id: ps1
    label: PlayStation 1
    games:
      - nfs2
      - "2xtreme"

# trailing comment
`;

const INLINE = `categories:
  - label: Party games   # tab name
    games: [overcooked2, towerfall]
  - label: Empty
logging:
  level: info
`;

/** What the launcher itself writes: no list is indented. */
const WRITTEN = `ui:
  language: en
categories:
- id: party
  label: Party
  games:
  - overcooked2
- label: Retro
  games: []
mqtt:
  host: broker.invalid
`;

/** The edited text, for an id that wasn't listed yet. */
function add(text: string, category: string, id = 'celeste'): string {
  const res = addGameToCategory(text, category, id);
  if (res.status === 'already-listed') throw new Error('unexpected');
  return res.text;
}

describe('listCategories', () => {
  it('reads explicit ids and falls back to the label slug', () => {
    expect(listCategories(BLOCK).map((c) => [c.id, c.label])).toEqual([
      ['halloween', 'Halloween'],
      ['ps1', 'PlayStation 1'],
    ]);
    expect(listCategories(INLINE).map((c) => [c.id, c.label])).toEqual([
      ['party-games', 'Party games'],
      ['empty', 'Empty'],
    ]);
  });

  it('is empty without categories', () => {
    expect(listCategories('ui:\n  language: en\n')).toEqual([]);
    expect(listCategories('categories: []\n')).toEqual([]);
  });
});

describe('addGameToCategory', () => {
  it('appends to a block list, keeping comments and blank lines', () => {
    const res = addGameToCategory(BLOCK, 'Halloween', 'retrospace');
    expect(res.status).toBe('added');
    if (res.status === 'already-listed') return;
    expect(res.text).toBe(
      BLOCK.replace('      - machine-party\n', '      - machine-party\n      - retrospace\n'),
    );
  });

  it('matches by id case-insensitively', () => {
    const res = addGameToCategory(BLOCK, 'PS1', 'crash');
    if (res.status === 'already-listed') throw new Error('unexpected');
    expect(res.text).toContain('      - "2xtreme"\n      - crash\n');
  });

  it('appends to an inline list and keeps the trailing comment', () => {
    const res = addGameToCategory(INLINE, 'party-games', 'celeste');
    if (res.status === 'already-listed') throw new Error('unexpected');
    expect(res.text).toContain('    games: [overcooked2, towerfall, celeste]\n');
    expect(res.text).toContain('  - label: Party games   # tab name\n');
  });

  it('adds a games key to a category that has none', () => {
    const res = addGameToCategory(INLINE, 'Empty', 'celeste');
    if (res.status === 'already-listed') throw new Error('unexpected');
    expect(res.text).toContain('  - label: Empty\n    games:\n      - celeste\nlogging:');
  });

  it('reports a game that is already listed', () => {
    expect(addGameToCategory(BLOCK, 'ps1', '2xtreme').status).toBe('already-listed');
    expect(addGameToCategory(INLINE, 'party games', 'towerfall').status).toBe('already-listed');
  });

  it('creates a new category when none matches', () => {
    const res = addGameToCategory(BLOCK, 'Indie', 'celeste');
    expect(res.status).toBe('created');
    if (res.status === 'already-listed') return;
    expect(res.text).toContain(
      '      - "2xtreme"\n\n  - label: Indie\n    games:\n      - celeste\n\n# trailing comment',
    );
  });

  it('turns an empty inline categories list into a block', () => {
    const res = addGameToCategory('categories: []\n# - label: example\n', 'Arcade', '1942');
    if (res.status === 'already-listed') throw new Error('unexpected');
    expect(res.text).toBe(
      'categories:\n  - label: Arcade\n    games:\n      - "1942"\n# - label: example\n',
    );
  });

  it('refuses a config without categories', () => {
    expect(() => addGameToCategory('ui: {}\n', 'Arcade', 'x')).toThrow(/categories/);
  });

  it('edits a config the launcher wrote, which indents no list', () => {
    expect(add(WRITTEN, 'Party')).toBe(
      WRITTEN.replace('  - overcooked2\n', '  - overcooked2\n  - celeste\n'),
    );
    expect(add(WRITTEN, 'Retro')).toBe(WRITTEN.replace('games: []', 'games: [celeste]'));
    expect(add(WRITTEN, 'Indie')).toBe(
      WRITTEN.replace('  games: []\n', '  games: []\n\n- label: Indie\n  games:\n    - celeste\n'),
    );
  });

  it('appends to a list of games at the indentation of its key', () => {
    const text = 'categories:\n  - label: Party\n    games:\n    - a\n  - label: Retro\n';
    expect(add(text, 'Party')).toBe(text.replace('    - a\n', '    - a\n    - celeste\n'));
  });

  it('appends to an inline list over several lines', () => {
    const wrapped =
      'categories:\n  - label: Party\n    games: [a, b, # ], or not\n            "1942"] # done\n';
    expect(add(wrapped, 'Party')).toBe(wrapped.replace('"1942"]', '"1942", celeste]'));
    const prettier =
      'categories:\n  - label: Party\n    games:\n      [\n        a,\n        b, # last\n      ]\n';
    expect(add(prettier, 'Party')).toBe(prettier.replace('b, #', 'b, celeste #'));
  });

  it('keeps Windows line ends', () => {
    const crlf = (text: string) => text.replaceAll('\n', '\r\n');
    for (const text of [BLOCK, INLINE, WRITTEN, 'categories: []\n'])
      for (const category of ['Halloween', 'Party games', 'Empty', 'Retro'])
        expect(add(crlf(text), category)).toBe(crlf(add(text, category)));
  });

  it('finds a category by a quoted label, and one whose dash stands alone', () => {
    const text = "categories:\n  -\n    label: 'Rock ''n'' Roll'\n    games: [a]\n";
    expect(add(text, "rock 'n' roll")).toBe(text.replace('[a]', '[a, celeste]'));
  });

  it('never creates a second category with an id that is taken: the launcher skips it', () => {
    expect(add(INLINE, 'Party games!')).toContain('games: [overcooked2, towerfall, celeste]');
  });

  it('writes a new label so that it reads back as it was given', () => {
    const labels = [
      'Co-op: 2 players',
      '#1 hits',
      '& more',
      '- x',
      '1990',
      'Yes',
      `Rock 'n' "Roll"`,
    ];
    for (const label of labels) {
      const config = Bun.YAML.parse(add(BLOCK, label)) as { categories: unknown[] };
      expect(config.categories.at(-1)).toEqual({ label, games: ['celeste'] });
    }
    expect(() => add(BLOCK, 'Par\x7fty')).toThrow(/control characters/);
  });

  it('quotes ids that read as a number', () => {
    for (const id of ['1942', '1e5', '0x10', '007', '1.5']) {
      expect(add(INLINE, 'Empty', id)).toContain(`      - "${id}"\n`);
      expect(add(INLINE, 'Party games', id)).toContain(`towerfall, "${id}"]\n`);
    }
  });

  it('refuses rather than change anything else, or write what the launcher cannot read', () => {
    const texts = [
      'categories: [{ label: Party, games: [a] }]\n',
      'categories:\n  - { label: Party, games: [a] }\n',
      'categories:\n  - label: Party\n    games: &p [a]\n  - label: All\n    games: *p\n',
      'categories: &all\n  - label: Party\n    games: [a]\nbackup: *all\n',
      'categories:\n  - &party\n    label: Party\n    games: [a]\nbackup: *party\n',
    ];
    for (const text of texts) expect(() => add(text, 'Party')).toThrow(/can't edit/);
    expect(() => add('categories: [\n', 'Party')).toThrow(/not valid YAML/);
  });
});

describe('slugify', () => {
  it('matches the launcher rule', () => {
    expect(slugify('Retro Classics!')).toBe('retro-classics');
    expect(slugify('  PlayStation 2 ')).toBe('playstation-2');
    expect(slugify('Über Spiele')).toBe('über-spiele');
    expect(slugify('!!!')).toBe('');
  });
});
