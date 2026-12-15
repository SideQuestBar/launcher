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

interface Rule {
  exclude: boolean;
  anchored: boolean;
  folder: boolean;
  segments: string[];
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
    segments: inner.replace(/^\//, '').split('/'),
  };
}

/** One name against `*`, `?` and `[a-z]` / `[!a-z]`, as a regular expression. */
function nameMatches(pattern: string, name: string): boolean {
  const literal = (s: string) => s.replace(/[\\^$.*+?()[\]{}|/]/g, '\\$&');
  let source = '';
  for (let i = 0; i < pattern.length; i++) {
    const c = pattern[i] as string;
    if (c === '*') source += '[^]*';
    else if (c === '?') source += '[^]';
    else if (c === '[') {
      const negated = pattern[i + 1] === '!' || pattern[i + 1] === '^';
      const first = i + 1 + (negated ? 1 : 0);
      const close = pattern.indexOf(']', first + 1);
      if (close < 0) {
        source += '\\[';
        continue;
      }
      const set = pattern.slice(first, close).replace(/[\\\]^[]/g, '\\$&');
      source += `[${negated ? '^' : ''}${set}]`;
      i = close;
    } else source += literal(c);
  }
  try {
    return new RegExp(`^${source}$`, 'u').test(name);
  } catch {
    // A range the wrong way round ([z-a]) matches nothing.
    return false;
  }
}

function segmentsMatch(pattern: string[], path: string[]): boolean {
  const [head, ...rest] = pattern;
  if (head === undefined) return path.length === 0;
  if (head === '**') {
    if (rest.length === 0) return path.length > 0;
    return Array.from({ length: path.length + 1 }, (_, skip) => skip).some((skip) =>
      segmentsMatch(rest, path.slice(skip)),
    );
  }
  const name = path[0];
  return name !== undefined && nameMatches(head, name) && segmentsMatch(rest, path.slice(1));
}

/**
 * Whether the file `path` (relative to the save folder) is part of the save:
 * the last rule that names it, or a folder it is in, decides. The launcher's
 * `Matcher::matches`.
 */
export function saveRulesMatch(lines: string[], path: string): boolean {
  const segments = path.split('/');
  const hits = (rule: Rule) =>
    segments.some((name, i) => {
      if (rule.folder && i === segments.length - 1) return false;
      return rule.anchored
        ? segmentsMatch(rule.segments, segments.slice(0, i + 1))
        : nameMatches(rule.segments[0] ?? '', name);
    });
  const last = lines
    .map(parseRule)
    .filter((r) => r !== undefined)
    .findLast(hits);
  return last !== undefined && !last.exclude;
}
