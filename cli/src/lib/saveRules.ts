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
