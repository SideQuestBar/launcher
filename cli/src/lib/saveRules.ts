// SPDX-License-Identifier: GPL-3.0-or-later
// The manifest's `saves` (which files are a player's progress), checked like
// the launcher does in `src-tauri/src/save_files.rs`. The web platform has
// the same checks in `shared/utils/save-rules.ts`. Keep the three in sync.

export const MAX_SAVE_RULES = 50;
export const MAX_SAVE_RULE_LENGTH = 512;

const bytes = (s: string) => new TextEncoder().encode(s).length;
// biome-ignore lint/suspicious/noControlCharactersInRegex: control characters are what it refuses
const BAD_CHARACTERS = /[\\\u0000-\u001f\u007f-\u009f]/;

/** Why `folder` can't be a save folder, or undefined when it can. */
export function saveFolderProblem(raw: string): string | undefined {
  const folder = raw.trim();
  if (!folder) return 'is empty';
  if (BAD_CHARACTERS.test(folder)) return "must use '/' between folders";
  let rest = folder;
  const start = /^(\{memoryCards\}|\{prefix\}|~)/.exec(folder);
  if (start) {
    rest = folder.slice(start[0].length);
    if (rest && !rest.startsWith('/')) return "needs a '/' after the placeholder or '~'";
  } else if (folder.startsWith('{')) {
    return "starts with an unknown placeholder ('{memoryCards}' and '{prefix}' exist)";
  } else if (/^\/+$/.test(folder)) {
    return "can't be the whole disk";
  }
  if (rest.split('/').includes('..')) return "can't contain '..'";
  return undefined;
}

/** Why one rule is unusable; blank lines and `#` comments are fine. */
export function saveRuleProblem(raw: string): string | undefined {
  const line = raw.trim();
  if (!line || line.startsWith('#')) return undefined;
  if (bytes(line) > MAX_SAVE_RULE_LENGTH) return 'is too long';
  if (BAD_CHARACTERS.test(line)) return "must use '/' between folders";
  let body = line.startsWith('!') ? line.slice(1).trimStart() : line;
  if (/^[~{]/.test(body)) return 'must be relative to the save folder';
  if (body.startsWith('./')) body = body.slice(2);
  const inner = body.replace(/\/+$/, '').replace(/^\//, '');
  if (!inner) return 'names no file';
  if (inner.split('/').some((s) => s === '' || s === '.' || s === '..'))
    return "can't contain '.', '..' or empty folder names";
  return undefined;
}

/** Everything wrong with a list of rules. */
export function saveRulesProblems(lines: string[]): string[] {
  const rules = lines.map((l) => l.trim()).filter((l) => l && !l.startsWith('#'));
  const problems = rules.flatMap((r) => {
    const problem = saveRuleProblem(r);
    return problem ? [`rule '${r}' ${problem}`] : [];
  });
  if (rules.length > MAX_SAVE_RULES) problems.push(`more than ${MAX_SAVE_RULES} rules`);
  if (rules.every((r) => r.startsWith('!'))) problems.push('the rules include nothing');
  return problems;
}

/** One place in a name: any number of characters (`*`), or one that `fits`. */
type NamePart = 'many' | ((c: number) => boolean);

interface Rule {
  exclude: boolean;
  anchored: boolean;
  folder: boolean;
  segments: ('**' | NamePart[])[];
}

const codePoints = (s: string) => Array.from(s, (c) => c.codePointAt(0) as number);
const code = (c: string) => c.charCodeAt(0);

/** One name of a rule: `*`, `?` and `[a-z]` / `[!a-z]`. */
function parseName(pattern: string): NamePart[] {
  const p = codePoints(pattern);
  const parts: NamePart[] = [];
  for (let i = 0; i < p.length; i++) {
    const c = p[i];
    if (c === code('*')) parts.push('many');
    else if (c === code('?')) parts.push(() => true);
    else {
      const negated = p[i + 1] === code('!') || p[i + 1] === code('^');
      const first = i + (negated ? 2 : 1);
      // A `]` right after the opening is a member, as in a shell.
      const close = c === code('[') ? p.indexOf(code(']'), first + 1) : -1;
      if (close < 0) {
        parts.push((x) => x === c);
        continue;
      }
      const ranges: [number, number][] = [];
      for (let j = first; j < close; j++) {
        const from = p[j] as number;
        if (j + 2 < close && p[j + 1] === code('-')) j += 2;
        ranges.push([from, p[j] as number]);
      }
      parts.push((x) => ranges.some(([from, to]) => from <= x && x <= to) !== negated);
      i = close;
    }
  }
  return parts;
}

function parseRule(raw: string): Rule | undefined {
  const line = raw.trim();
  if (!line || line.startsWith('#') || saveRuleProblem(line)) return undefined;
  const exclude = line.startsWith('!');
  const body = (exclude ? line.slice(1).trimStart() : line).replace(/^\.\//, '');
  const inner = body.replace(/\/+$/, '');
  return {
    exclude,
    anchored: inner.includes('/'),
    folder: body.endsWith('/'),
    segments: inner
      .replace(/^\//, '')
      .split('/')
      .map((s) => (s === '**' ? s : parseName(s))),
  };
}

// Both loops below only ever go back to the last `*` / `**`. Trying every way
// to spread the characters over all of them takes minutes for a rule like
// `*a*a*a*a*b`, and a game's developer writes the rules.

function nameMatches(pattern: '**' | NamePart[], name: number[]): boolean {
  // Alone in a rule, `**` is a name like `*`.
  if (pattern === '**') return true;
  let [p, n, star, starAt] = [0, 0, -1, 0];
  while (n < name.length) {
    const part = pattern[p];
    if (part === 'many') {
      star = p++;
      starAt = n;
    } else if (part?.(name[n] as number)) {
      p++;
      n++;
    } else {
      if (star < 0) return false;
      p = star + 1;
      n = ++starAt;
    }
  }
  return pattern.slice(p).every((part) => part === 'many');
}

function segmentsMatch(pattern: Rule['segments'], path: number[][]): boolean {
  let [p, n, star, starAt] = [0, 0, -1, 0];
  while (n < path.length) {
    const segment = pattern[p];
    if (segment === '**') {
      // At the end: everything inside, not the folder itself.
      if (p === pattern.length - 1) return true;
      star = p++;
      starAt = n;
    } else if (segment && nameMatches(segment, path[n] as number[])) {
      p++;
      n++;
    } else {
      if (star < 0) return false;
      p = star + 1;
      n = ++starAt;
    }
  }
  return p === pattern.length;
}

/**
 * Tells whether the file `path` (relative to the save folder) is part of the
 * save: the last rule that names it, or a folder it is in, decides. The
 * launcher's `Matcher::matches`.
 */
export function saveMatcher(lines: string[]): (path: string) => boolean {
  const rules = lines.map(parseRule).filter((r) => r !== undefined);
  return (path) => {
    const segments = path.split('/').map(codePoints);
    const last = rules.findLast((rule) =>
      segments.some((name, i) => {
        if (rule.folder && i === segments.length - 1) return false;
        return rule.anchored
          ? segmentsMatch(rule.segments, segments.slice(0, i + 1))
          : nameMatches(rule.segments[0] ?? [], name);
      }),
    );
    return last !== undefined && !last.exclude;
  };
}
