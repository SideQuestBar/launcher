// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from 'bun:test';
import { saveRulesMatch } from '../src/lib/saveRules';

describe('saveRulesMatch', () => {
  // The cases of `rules_include_like_gitignore_excludes` in save_files.rs.
  const cases: [string[], string[], string[]][] = [
    [['*.sav'], ['a.sav', 'deep/er/b.sav'], ['a.sav.bak', 'sav']],
    [['/*.sav'], ['a.sav'], ['deep/b.sav']],
    [['Saves/'], ['Saves/1.dat', 'x/Saves/y/2.dat'], ['Saves', 'saves/1.dat']],
    [['Saves'], ['Saves', 'Saves/1.dat'], ['MySaves/1.dat']],
    [['/Saves/'], ['Saves/1.dat'], ['x/Saves/1.dat']],
    [['data/slot?.bin'], ['data/slot1.bin'], ['data/slot10.bin', 'x/data/slot1.bin']],
    [['data/**/*.bin'], ['data/a.bin', 'data/x/y/a.bin'], ['a.bin', 'data/a.txt']],
    [['data/**'], ['data/a', 'data/x/b'], ['data', 'x']],
    [['**/end.sav'], ['end.sav', 'a/b/end.sav'], ['a/bend.sav']],
    [['slot[1-3].sav'], ['slot2.sav'], ['slot4.sav']],
    [['slot[!1-3].sav'], ['slot4.sav'], ['slot1.sav']],
    [['*'], ['a', '.hidden', 'x/y'], []],
    [
      ['# everything but the settings', '', '*', '!settings.*', '!logs/'],
      ['a.sav', 'x/b.sav'],
      ['settings.ini', 'x/settings.cfg', 'logs/today.txt', 'x/logs/y/z'],
    ],
    [
      ['Saves/**', '!Saves/logs/', 'Saves/logs/keep.sav'],
      ['Saves/logs/keep.sav', 'Saves/a'],
      ['Saves/logs/b'],
    ],
    [['Burnout 3*.ps2'], ['Burnout 3 - Takedown.ps2'], ['Burnout 2.ps2']],
  ];
  it('includes like the launcher', () => {
    for (const [rules, included, leftOut] of cases) {
      for (const p of included)
        expect([rules, p, saveRulesMatch(rules, p)]).toEqual([rules, p, true]);
      for (const p of leftOut)
        expect([rules, p, saveRulesMatch(rules, p)]).toEqual([rules, p, false]);
    }
  });
});
