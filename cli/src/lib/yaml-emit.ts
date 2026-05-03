// SPDX-License-Identifier: GPL-3.0-or-later
// Small YAML emitter for the manifests side-launcher-cli writes. `Bun.YAML.stringify`
// is used nowhere here on purpose: a generated manifest is a starting point
// people hand-edit, so it needs flow lists for short scalars (`[US, CA]`),
// a literal block for the description and guidance comments - none of
// which a generic stringifier produces. Anything that isn't obviously safe
// as a plain scalar is JSON-quoted (valid YAML double-quoted syntax).

type Scalar = string | number | boolean | null | undefined;

const RESERVED = /^(true|false|null|yes|no|on|off|y|n|~)$/i;

export function isScalar(v: unknown): v is Scalar {
  return v === null || v === undefined || ['string', 'number', 'boolean'].includes(typeof v);
}

export function scalar(v: Scalar): string {
  if (v === null || v === undefined) return 'null';
  if (typeof v !== 'string') return String(v);
  if (v === '') return '""';
  const plain =
    /^[A-Za-z_/~][A-Za-z0-9 _./()~+'&-]*$/.test(v) &&
    !RESERVED.test(v) &&
    !/\s$/.test(v) &&
    !v.includes(' #');
  return plain ? v : JSON.stringify(v);
}

/** Emits a mapping at `indent` spaces as YAML lines. */
export function emitMapping(obj: Record<string, unknown>, indent = 0): string[] {
  const pad = ' '.repeat(indent);
  const lines: string[] = [];
  for (const [key, value] of Object.entries(obj)) {
    if (value === undefined) continue;
    const k = scalar(key);
    if (isScalar(value)) {
      lines.push(`${pad}${k}: ${scalar(value)}`);
    } else if (Array.isArray(value)) {
      if (value.length === 0) lines.push(`${pad}${k}: []`);
      else if (value.every(isScalar)) lines.push(`${pad}${k}: [${value.map(scalar).join(', ')}]`);
      else {
        lines.push(`${pad}${k}:`);
        lines.push(...emitSequence(value, indent + 2));
      }
    } else if (typeof value === 'object') {
      const entries = value as Record<string, unknown>;
      if (Object.keys(entries).length === 0) lines.push(`${pad}${k}: {}`);
      else {
        lines.push(`${pad}${k}:`);
        lines.push(...emitMapping(entries, indent + 2));
      }
    }
  }
  return lines;
}

/** Emits a block sequence whose dashes sit at `indent` spaces. */
export function emitSequence(items: unknown[], indent = 0): string[] {
  const pad = ' '.repeat(indent);
  const lines: string[] = [];
  for (const item of items) {
    if (isScalar(item)) lines.push(`${pad}- ${scalar(item)}`);
    else if (Array.isArray(item))
      lines.push(`${pad}- [${item.map((i) => scalar(i as Scalar)).join(', ')}]`);
    else {
      const inner = emitMapping(item as Record<string, unknown>, indent + 2);
      if (inner.length === 0) lines.push(`${pad}- {}`);
      else {
        inner[0] = `${pad}- ${inner[0].trimStart()}`;
        lines.push(...inner);
      }
    }
  }
  return lines;
}

/** Greedy word wrap; used for literal-block paragraphs. */
export function wrap(text: string, width: number): string[] {
  const out: string[] = [];
  let line = '';
  for (const word of text.split(/\s+/).filter(Boolean)) {
    if (line && line.length + 1 + word.length > width) {
      out.push(line);
      line = word;
    } else line = line ? `${line} ${word}` : word;
  }
  if (line) out.push(line);
  return out;
}

/**
 * `key: |` literal block with one wrapped paragraph per entry, blank line
 * between paragraphs. The launcher re-joins wrapped lines, so wrapping is
 * purely cosmetic.
 */
export function emitParagraphBlock(key: string, paragraphs: string[], indent = 0): string[] {
  const pad = ' '.repeat(indent);
  const lines = [`${pad}${key}: |`];
  paragraphs.forEach((p, i) => {
    if (i > 0) lines.push('');
    for (const l of wrap(p, 88 - indent)) lines.push(`${pad}  ${l}`);
  });
  return lines;
}
