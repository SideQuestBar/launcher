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
});

describe('slugify', () => {
  it('matches the launcher rule', () => {
    expect(slugify('Retro Classics!')).toBe('retro-classics');
    expect(slugify('  PlayStation 2 ')).toBe('playstation-2');
    expect(slugify('Über Spiele')).toBe('über-spiele');
    expect(slugify('!!!')).toBe('');
  });
});
