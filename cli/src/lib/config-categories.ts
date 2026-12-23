// SPDX-License-Identifier: GPL-3.0-or-later
// Adds a game id to a category in config.yaml as a plain text edit, so the
// operator's comments and layout survive (a YAML round-trip would drop
// them). Understands these shapes, the lists indented or, as the launcher
// writes them itself, not:
//
//   categories: []                    categories:
//                                       - id: ps2
//   categories:                           label: PlayStation 2
//     - label: Party                      games:
//       games: [a, b]                       - thps4
//
// The launcher doesn't start with a config.yaml it can't read, so an edit
// only counts when the text then says what it said before plus the one game.

import { scalar } from './yaml-emit';

type Mapping = Record<string, unknown>;

const isMapping = (value: unknown): value is Mapping =>
  typeof value === 'object' && value !== null && !Array.isArray(value);

export interface CategoryEntry {
  id: string;
  label: string;
  games: string[];
}

/** Same rule as `slugify` in src-tauri/src/games.rs: the default category id. */
export function slugify(label: string): string {
  let out = '';
  for (const c of label.toLowerCase()) {
    if (/[\p{L}\p{N}]/u.test(c)) out += c;
    else if (out !== '' && !out.endsWith('-')) out += '-';
  }
  return out.replace(/-+$/, '');
}

function parseConfig(text: string): Mapping {
  try {
    const config = Bun.YAML.parse(text);
    return isMapping(config) ? config : {};
  } catch (err) {
    throw new Error(`config.yaml is not valid YAML: ${(err as Error).message}`);
  }
}

/** The configured categories, with the ids `resolve_categories` in games.rs gives them. */
export function listCategories(text: string): CategoryEntry[] {
  const { categories } = parseConfig(text);
  if (!Array.isArray(categories)) return [];
  return categories.map((entry: unknown, i) => {
    const { id, label, games } = isMapping(entry) ? entry : {};
    const text = (value: unknown) => String(value ?? '');
    return {
      id: text(id).trim() ? text(id) : slugify(text(label)) || `category-${i + 1}`,
      label: text(label),
      games: Array.isArray(games) ? games.map(text) : [],
    };
  });
}

export type AddResult =
  | { status: 'added'; text: string; categoryId: string }
  | { status: 'created'; text: string; categoryId: string }
  | { status: 'already-listed'; categoryId: string };

/**
 * Adds `gameId` to the category whose id or label matches `category`
 * (case-insensitive). When none matches, a new category with that label is
 * appended. Throws, with the reason, when it can't do so safely.
 */
export function addGameToCategory(text: string, category: string, gameId: string): AddResult {
  const label = category.trim();
  if (/[\p{Cc}\ufeff\ufffe\uffff]/u.test(label))
    throw new Error("a category's name can't contain control characters");
  const config = parseConfig(text);
  if (!('categories' in config)) throw new Error('config.yaml has no top-level `categories:` key');

  const known = listCategories(text);
  const same = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();
  let index = known.findIndex((c) => same(c.id, label) || same(c.label, label));
  // The launcher skips a second category with the same id.
  if (index < 0) index = known.findIndex((c) => c.id === slugify(label));
  const found = known.at(index);
  if (index >= 0 && found?.games.includes(gameId))
    return { status: 'already-listed', categoryId: found.id };

  const edited = index < 0 ? addCategory(text, label, gameId) : addToEntry(text, index, gameId);
  const categories = ((config.categories ?? []) as Mapping[]).map((entry, i) =>
    i === index ? { ...entry, games: [...((entry.games ?? []) as unknown[]), gameId] } : entry,
  );
  if (index < 0) categories.push({ label, games: [gameId] });
  if (edited === undefined || !readsAs(edited, { ...config, categories }))
    throw new Error("config.yaml lists its categories in a way this command can't edit");

  if (index >= 0 && found) return { status: 'added', text: edited, categoryId: found.id };
  const id = slugify(label) || `category-${categories.length}`;
  return { status: 'created', text: edited, categoryId: id };
}

function readsAs(text: string, expected: Mapping): boolean {
  try {
    return Bun.deepEquals(Bun.YAML.parse(text), expected, true);
  } catch {
    return false;
  }
}

interface Line {
  /** Without its line break. */
  text: string;
  /** Where it starts in the file. */
  start: number;
}

function readLines(text: string): Line[] {
  let start = 0;
  return text.split('\n').map((raw) => {
    const line = { text: raw.replace(/\r$/, ''), start };
    start += raw.length + 1;
    return line;
  });
}

const indentOf = (line: string) => line.length - line.trimStart().length;
const isBlankOrComment = (line: string) => /^\s*(#.*)?$/.test(line);
const keyPattern = (key: string) => new RegExp(`^ *(["']?)${key}\\1 *:(?=\\s|$)`);

/** Inserts `added` below `line`, with the file's kind of line breaks. */
function insertAfter(text: string, line: Line, added: string[]): string {
  const eol = text.includes('\r\n') ? '\r\n' : '\n';
  const at = line.start + line.text.length;
  return text.slice(0, at) + added.map((l) => eol + l).join('') + text.slice(at);
}

/** The block list below `lines[head]`: its indentation, its items' first lines and its last line. */
function blockList(lines: Line[], head: number, minIndent: number) {
  const items: number[] = [];
  let indent = -1;
  let last = head;
  for (let i = head + 1; i < lines.length; i++) {
    const { text } = lines[i];
    if (isBlankOrComment(text)) continue;
    const at = indentOf(text);
    const isItem = /^ *-( |$)/.test(text);
    if (indent < 0 && isItem && at >= minIndent) indent = at;
    if (indent < 0 || at < indent || (at === indent && !isItem)) break;
    if (at === indent) items.push(i);
    last = i;
  }
  return { indent, items, last };
}

function addCategory(text: string, label: string, gameId: string): string | undefined {
  const lines = readLines(text);
  const head = lines.findIndex((line) => keyPattern('categories').test(line.text));
  if (head < 0) return undefined;
  const list = blockList(lines, head, 0);
  const pad = ' '.repeat(list.indent < 0 ? 2 : list.indent);
  const created = [
    `${pad}- label: ${scalar(label)}`,
    `${pad}  games:`,
    `${pad}    - ${scalar(gameId)}`,
  ];
  if (list.items.length > 0) return insertAfter(text, lines[list.last], ['', ...created]);
  const { start, text: line } = lines[head];
  const opened = { start, text: line.replace(/:\s*\[\s*\]/, ':') };
  const rest = text.slice(start + line.length);
  return insertAfter(text.slice(0, start) + opened.text + rest, opened, created);
}

/** Adds the game to the `index`th entry of `categories`. */
function addToEntry(text: string, index: number, gameId: string): string | undefined {
  const lines = readLines(text);
  const head = lines.findIndex((line) => keyPattern('categories').test(line.text));
  if (head < 0) return undefined;
  const list = blockList(lines, head, 0);
  const first = list.items.at(index);
  if (first === undefined) return undefined;
  const entry = lines.slice(first, list.items[index + 1] ?? list.last + 1);
  // Without its `-`, the first line looks like the ones below it.
  entry[0] = { ...entry[0], text: entry[0].text.replace('-', ' ') };
  const content = entry.filter((line) => !isBlankOrComment(line.text));
  const lastLine = content.at(-1);
  if (!lastLine) return undefined;

  const keyIndent = indentOf(content[0].text);
  const pad = ' '.repeat(keyIndent);
  const key = entry.findIndex(
    ({ text }) => indentOf(text) === keyIndent && keyPattern('games').test(text),
  );
  const newItem = `${pad}  - ${scalar(gameId)}`;
  if (key < 0) return insertAfter(text, lastLine, [`${pad}games:`, newItem]);

  // The value starts behind the key or on a line further down.
  const column = keyPattern('games').exec(entry[key].text)?.[0].length ?? 0;
  if (!isBlankOrComment(entry[key].text.slice(column)))
    return addToInlineList(text, entry[key].start + column, gameId);
  const below = entry.slice(key + 1).find((line) => !isBlankOrComment(line.text));
  if (below?.text.trimStart().startsWith('[')) return addToInlineList(text, below.start, gameId);
  const games = blockList(entry, key, keyIndent);
  if (games.items.length === 0) return insertAfter(text, entry[key], [newItem]);
  const item = `${' '.repeat(games.indent)}- ${scalar(gameId)}`;
  return insertAfter(text, entry[games.last], [item]);
}

/** Adds the game to the `[a, b]` that starts at or behind `from`, on one line or several. */
function addToInlineList(text: string, from: number, gameId: string): string | undefined {
  const list = /\s*\[((?:[^[\]{}"'#]|"[^"]*"|'[^']*'|(?<=\s)#.*)*)\]/y;
  list.lastIndex = from;
  const inner = list.exec(text)?.[1];
  if (inner === undefined) return undefined;
  const last = [...inner.matchAll(/"[^"]*"|'[^']*'|(?<=\s)#.*|[^\s"'#]+/g)]
    .filter(([token]) => !token.startsWith('#'))
    .at(-1);
  const at = list.lastIndex - 1 - inner.length + (last ? last.index + last[0].length : 0);
  const separator = last ? (last[0].endsWith(',') ? ' ' : ', ') : '';
  return text.slice(0, at) + separator + scalar(gameId) + text.slice(at);
}
