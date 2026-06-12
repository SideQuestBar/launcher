// SPDX-License-Identifier: GPL-3.0-or-later
/**
 * Assert that every key in src/i18n/en.ts also exists in de.ts and fr.ts
 * (and vice versa), and that each translation uses the exact same set of
 * `{{ placeholder }}` variables as the English source. Catches drift before
 * a release would render a raw key string or a raw `{{ titel }}` into the
 * UI for a mistranslated locale.
 *
 * Run with:  bun run scripts/check-i18n.ts
 * Exit code 1 on mismatch.
 */

import en from '../src/i18n/en';
import de from '../src/i18n/de';
import fr from '../src/i18n/fr';

type Dict = Record<string, unknown>;

function flatten(obj: Dict, prefix = ''): string[] {
  const out: string[] = [];
  for (const [key, value] of Object.entries(obj)) {
    const full = prefix ? `${prefix}.${key}` : key;
    if (value && typeof value === 'object' && !Array.isArray(value)) {
      out.push(...flatten(value as Dict, full));
    } else {
      out.push(full);
    }
  }
  return out.sort();
}

const enKeys = flatten(en as unknown as Dict);
const deKeys = flatten(de as unknown as Dict);
const frKeys = flatten(fr as unknown as Dict);

function diff(a: string[], b: string[]): string[] {
  const setB = new Set(b);
  return a.filter((k) => !setB.has(k));
}

const problems: string[] = [];

const missingInDe = diff(enKeys, deKeys);
const missingInFr = diff(enKeys, frKeys);
const extraInDe = diff(deKeys, enKeys);
const extraInFr = diff(frKeys, enKeys);

if (missingInDe.length) problems.push(`Missing in de.ts:\n  ${missingInDe.join('\n  ')}`);
if (missingInFr.length) problems.push(`Missing in fr.ts:\n  ${missingInFr.join('\n  ')}`);
if (extraInDe.length) problems.push(`Extra in de.ts (not in en.ts):\n  ${extraInDe.join('\n  ')}`);
if (extraInFr.length) problems.push(`Extra in fr.ts (not in en.ts):\n  ${extraInFr.join('\n  ')}`);

function flattenValues(obj: Dict, prefix = ''): Map<string, string> {
  const out = new Map<string, string>();
  for (const [key, value] of Object.entries(obj)) {
    const full = prefix ? `${prefix}.${key}` : key;
    if (value && typeof value === 'object' && !Array.isArray(value)) {
      for (const [k, v] of flattenValues(value as Dict, full)) out.set(k, v);
    } else if (typeof value === 'string') {
      out.set(full, value);
    }
  }
  return out;
}

function placeholders(template: string): string {
  // Set-deduped: a translation may legitimately repeat a placeholder the
  // English source uses once.
  const names = [...template.matchAll(/\{\{\s*([\w.]+)\s*\}\}/g)].map((m) => m[1]);
  return [...new Set(names)].sort().join(', ');
}

const enValues = flattenValues(en as unknown as Dict);
for (const [name, dict] of [
  ['de.ts', de],
  ['fr.ts', fr],
] as const) {
  const values = flattenValues(dict as unknown as Dict);
  const mismatches: string[] = [];
  for (const [key, enText] of enValues) {
    const other = values.get(key);
    if (other === undefined) continue; // already reported as a missing key
    const expected = placeholders(enText);
    const actual = placeholders(other);
    if (expected !== actual) {
      mismatches.push(`${key}: en has [${expected}], ${name} has [${actual}]`);
    }
  }
  if (mismatches.length) {
    problems.push(`Placeholder mismatch in ${name}:\n  ${mismatches.join('\n  ')}`);
  }
}

if (problems.length > 0) {
  console.error('i18n parity check failed:\n');
  for (const p of problems) console.error(`${p}\n`);
  process.exit(1);
}

console.log(`✓ i18n parity OK (${enKeys.length} keys + placeholders across en / de / fr)`);
