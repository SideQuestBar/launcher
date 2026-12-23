// SPDX-License-Identifier: GPL-3.0-or-later
// Reads a manifest as strictly as the launcher does (serde_norway, on
// libyaml). `Bun.YAML` takes more: characters libyaml refuses, a key given
// twice (the last one wins), a key that is a number, and `<<`, which is a key
// like any other to the launcher.

import { isUtf8 } from 'node:buffer';
import fs from 'node:fs';

/** Throws when the file isn't UTF-8, like the launcher, instead of replacing characters. */
export function readUtf8(file: string): string {
  const bytes = fs.readFileSync(file);
  if (!isUtf8(bytes)) throw new Error('it is not saved as UTF-8');
  return bytes.toString('utf8');
}

/** What libyaml refuses, wherever it is. */
const CONTROL_CHARACTER = /[^\t\n\r\x20-\x7e\x85\xa0-\ud7ff\ue000-\ufffd\u{10000}-\u{10ffff}]/u;

/** What libyaml ends a line at besides the usual, like text pasted from a web page may hold. */
const LINE_BREAK = /[\x85\u2028\u2029]/g;

/**
 * A key: at the start of a line (behind any `- `), or behind `{` or `,`. Text
 * that only looks like one is found as well, which does no harm.
 */
const KEY =
  /(^[ \t]*(?:- +)*|[{,]\s*)("(?:[^"\\\n]|\\.)*"(?=\s*:)|'(?:[^'\n]|'')*'(?=\s*:)|[^\s"'#&*!|>%@`{}[\],?:-][^\n#{}[\],:]*(?=:(?:\s|$)))/gm;

/** Plain scalars that are null, a boolean or a number to the launcher. */
const NOT_TEXT =
  /^(?:~|null|Null|NULL|true|True|TRUE|false|False|FALSE|[-+]?(?:0|[1-9]\d*|0x[\da-fA-F]+|0o[0-7]+|0b[01]+|(?:\d+\.\d*|\.\d+|\d+(?=[eE]))(?:[eE][-+]?\d+)?|\.(?:inf|Inf|INF|nan|NaN|NAN)))$/;

// A key is parsed with its number in the text between these two.
const MARK = /\ue000(\d+)\ue001/g;

/**
 * Parses the YAML of the file `name`; `problems` is what the launcher refuses
 * and `Bun.YAML` doesn't.
 */
export function parseYaml(text: string, name: string): { value: unknown; problems: string[] } {
  const problems: string[] = [];
  const invisible = (found: RegExpMatchArray) => {
    const line = text.slice(0, found.index).split('\n').length;
    const code = found[0].charCodeAt(0).toString(16).toUpperCase().padStart(4, '0');
    problems.push(`${name}: line ${line} holds an invisible character (U+${code}) - remove it`);
  };
  if (text.startsWith('\ufeff'))
    problems.push(`${name} starts with a byte order mark - save it as UTF-8 without BOM`);
  const control = CONTROL_CHARACTER.exec(text);
  if (control) invisible(control);

  const keys: string[] = [];
  const lines = text.replace(/^\ufeff/, '').replace(LINE_BREAK, '\n');
  const marked = lines.replace(KEY, (_, before: string, key: string) => {
    const mark = `\ue000${keys.push(key.trimEnd()) - 1}\ue001`;
    const quote = /["']$/.exec(key)?.[0] ?? '';
    return before + key.slice(0, key.length - quote.length).trimEnd() + mark + quote;
  });

  const seen = new Map<unknown, unknown>();
  const unmark = (value: unknown, where: string): unknown => {
    if (typeof value === 'string') return value.replace(MARK, '');
    if (typeof value !== 'object' || value === null) return value;
    const known = seen.get(value);
    if (known) return known;
    if (Array.isArray(value)) {
      const list: unknown[] = [];
      seen.set(value, list);
      for (const [i, item] of value.entries()) list.push(unmark(item, `${where}[${i + 1}]`));
      return list;
    }
    const mapping: Record<string, unknown> = {};
    seen.set(value, mapping);
    const prefix = where && `${where}: `;
    for (const [markedKey, item] of Object.entries(value)) {
      const key = markedKey.replace(MARK, '');
      const written = keys[Number([...markedKey.matchAll(MARK)].at(-1)?.[1])];
      if (written !== undefined && NOT_TEXT.test(written))
        problems.push(`${prefix}the key ${written} must be text - put it in quotes`);
      if (Object.hasOwn(mapping, key)) problems.push(`${prefix}'${key}' is given twice`);
      const child = unmark(item, where ? `${where}.${key}` : key);
      Object.defineProperty(mapping, key, {
        value: child,
        enumerable: true,
        configurable: true,
        writable: true,
      });
    }
    return mapping;
  };
  let parsed: unknown;
  try {
    parsed = Bun.YAML.parse(marked);
  } catch {
    const value: unknown = Bun.YAML.parse(text);
    // It is valid without the odd line breaks.
    const found = [...text.matchAll(LINE_BREAK)][0];
    if (found) invisible(found);
    return { value, problems };
  }
  return { value: unmark(parsed, ''), problems };
}
