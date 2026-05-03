// SPDX-License-Identifier: GPL-3.0-or-later
// Adds a game id to a category in config.yaml as a plain text edit, so the
// operator's comments and layout survive (a YAML round-trip would drop
// them). Understands the shapes the launcher's own templates produce:
//
//   categories: []                    categories:
//                                       - id: ps2
//   categories:                           label: PlayStation 2
//     - label: Party                      games:
//       games: [a, b]                       - thps4

export interface CategoryEntry {
  id: string;
  label: string;
  /** Line index of the `- ` that starts the entry. */
  start: number;
  /** Line index one past the entry's last line. */
  end: number;
  /** Indentation of the entry's keys (the `-` column + 2). */
  keyIndent: number;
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

const indentOf = (line: string) => line.length - line.trimStart().length;
const isBlankOrComment = (line: string) => /^\s*(#.*)?$/.test(line);

function scalar(raw: string): string {
  const value = raw.replace(/\s+#.*$/, '').trim();
  const quoted = /^(['"])(.*)\1$/.exec(value);
  return quoted ? quoted[2] : value;
}

function findCategoriesLine(lines: string[]): number {
  return lines.findIndex((l) => /^categories:/.test(l));
}

/** End (exclusive) of the top-level `categories:` block. */
function blockEnd(lines: string[], from: number): number {
  let end = from + 1;
  for (let i = from + 1; i < lines.length; i++) {
    if (isBlankOrComment(lines[i])) continue;
    if (indentOf(lines[i]) === 0) break;
    end = i + 1;
  }
  return end;
}

export function listCategories(text: string): CategoryEntry[] {
  const lines = text.split('\n');
  const head = findCategoriesLine(lines);
  if (head < 0) return [];
  const end = blockEnd(lines, head);
  const entries: CategoryEntry[] = [];
  let listIndent = -1;
  for (let i = head + 1; i < end; i++) {
    const line = lines[i];
    if (isBlankOrComment(line)) continue;
    const dash = /^(\s*)- /.exec(line);
    if (dash && (listIndent < 0 || dash[1].length === listIndent)) {
      listIndent = dash[1].length;
      const prev = entries.at(-1);
      if (prev) prev.end = lastContentLine(lines, prev.start, i) + 1;
      entries.push({ id: '', label: '', start: i, end, keyIndent: listIndent + 2 });
    }
  }
  const last = entries.at(-1);
  if (last) last.end = lastContentLine(lines, last.start, end) + 1;

  for (const entry of entries) {
    let explicitId = '';
    for (let i = entry.start; i < entry.end; i++) {
      // The first key shares its line with the `- `.
      const body = i === entry.start ? lines[i].replace(/^\s*- /, '') : lines[i];
      if (i !== entry.start && indentOf(lines[i]) !== entry.keyIndent) continue;
      const kv = /^\s*(id|label):\s*(.*)$/.exec(body);
      if (kv?.[1] === 'id') explicitId = scalar(kv[2]);
      if (kv?.[1] === 'label') entry.label = scalar(kv[2]);
    }
    entry.id = explicitId || slugify(entry.label);
  }
  return entries;
}

function lastContentLine(lines: string[], from: number, before: number): number {
  let last = from;
  for (let i = from; i < before; i++) if (!isBlankOrComment(lines[i])) last = i;
  return last;
}

/** Quote ids YAML would otherwise read as a number or boolean (`2xtreme` is fine). */
function yamlId(id: string): string {
  return /^[-+]?[\d.]+$|^(true|false|null|yes|no|on|off|~)$/i.test(id) ? `"${id}"` : id;
}

export type AddResult =
  | { status: 'added'; text: string; categoryId: string }
  | { status: 'created'; text: string; categoryId: string }
  | { status: 'already-listed'; categoryId: string };

/**
 * Adds `gameId` to the category whose id or label matches `category`
 * (case-insensitive). When none matches, a new category with that label is
 * appended. Throws when config.yaml has no recognisable `categories:` key.
 */
export function addGameToCategory(text: string, category: string, gameId: string): AddResult {
  const lines = text.split('\n');
  const head = findCategoriesLine(lines);
  if (head < 0) throw new Error('config.yaml has no top-level `categories:` key');
  const wanted = category.trim().toLowerCase();
  const entry = listCategories(text).find(
    (c) => c.id.toLowerCase() === wanted || c.label.toLowerCase() === wanted,
  );

  if (!entry) {
    const pad = ' '.repeat(listCategories(text)[0]?.keyIndent ?? 4);
    const dashPad = pad.slice(2);
    const created = [
      `${dashPad}- label: ${category.trim()}`,
      `${pad}games:`,
      `${pad}  - ${yamlId(gameId)}`,
    ];
    if (/^categories:\s*\[\s*\]/.test(lines[head])) {
      lines.splice(head, 1, 'categories:', ...created);
    } else {
      const end = blockEnd(lines, head);
      lines.splice(end, 0, ...(listCategories(text).length > 0 ? ['', ...created] : created));
    }
    return { status: 'created', text: lines.join('\n'), categoryId: slugify(category) };
  }

  const pad = ' '.repeat(entry.keyIndent);
  for (let i = entry.start; i < entry.end; i++) {
    const body = i === entry.start ? `${pad}${lines[i].replace(/^\s*- /, '')}` : lines[i];
    const games = /^(\s*)games:\s*(.*)$/.exec(body);
    if (!games || games[1].length !== entry.keyIndent) continue;
    const rest = games[2].replace(/\s+#.*$/, '').trim();

    if (rest.startsWith('[')) {
      const inner = rest.slice(1, rest.lastIndexOf(']'));
      const ids = inner
        .split(',')
        .map((s) => scalar(s))
        .filter(Boolean);
      if (ids.includes(gameId)) return { status: 'already-listed', categoryId: entry.id };
      const updated = `[${[
        ...inner
          .split(',')
          .map((s) => s.trim())
          .filter(Boolean),
        yamlId(gameId),
      ].join(', ')}]`;
      lines[i] = lines[i].replace(rest, updated);
      return { status: 'added', text: lines.join('\n'), categoryId: entry.id };
    }

    // Block list: the items directly under `games:`.
    let insertAt = i + 1;
    let itemIndent = entry.keyIndent + 2;
    for (let j = i + 1; j < entry.end; j++) {
      if (isBlankOrComment(lines[j])) continue;
      const item = /^(\s*)- (.*)$/.exec(lines[j]);
      if (!item || item[1].length <= entry.keyIndent) break;
      itemIndent = item[1].length;
      if (scalar(item[2]) === gameId) return { status: 'already-listed', categoryId: entry.id };
      insertAt = j + 1;
    }
    lines.splice(insertAt, 0, `${' '.repeat(itemIndent)}- ${yamlId(gameId)}`);
    return { status: 'added', text: lines.join('\n'), categoryId: entry.id };
  }

  // Category without a `games:` key yet.
  lines.splice(entry.end, 0, `${pad}games:`, `${pad}  - ${yamlId(gameId)}`);
  return { status: 'added', text: lines.join('\n'), categoryId: entry.id };
}
