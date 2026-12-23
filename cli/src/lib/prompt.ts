// SPDX-License-Identifier: GPL-3.0-or-later
// Line-oriented prompts on top of `Bun.stdin`. The global `prompt()` can't
// tell an empty answer from a closed stdin, which matters when answers are
// piped in; this reader does, and `--yes` can accept every default.

import { CliError } from './ui';

const decoder = new TextDecoder();
let reader: ReadableStreamDefaultReader<Uint8Array> | undefined;
let buffer = '';
let closed = false;
let autoAccept = false;

export class InputClosed extends Error {
  constructor() {
    super('input closed before all questions were answered');
  }
}

/** With `--yes`, every question is answered with its default (blank when it has none). */
export function acceptDefaults(enabled: boolean): void {
  autoAccept = enabled;
}

async function readLine(): Promise<string | null> {
  for (;;) {
    const nl = buffer.indexOf('\n');
    if (nl >= 0) {
      const line = buffer.slice(0, nl);
      buffer = buffer.slice(nl + 1);
      return line.replace(/\r$/, '');
    }
    if (closed) {
      if (buffer === '') return null;
      const rest = buffer;
      buffer = '';
      return rest;
    }
    reader ??= Bun.stdin.stream().getReader();
    const { value, done } = await reader.read();
    if (done) closed = true;
    else buffer += decoder.decode(value, { stream: true });
  }
}

/** Asks a question; an empty answer yields `defaultValue` when given. */
export async function ask(label: string, defaultValue?: string): Promise<string> {
  const hint = defaultValue ? ` (${defaultValue})` : '';
  if (autoAccept) {
    process.stdout.write(`${label}${hint}: ${defaultValue ?? ''}\n`);
    return defaultValue ?? '';
  }
  process.stdout.write(`${label}${hint}: `);
  const line = await readLine();
  if (line === null) {
    process.stdout.write('\n');
    throw new InputClosed();
  }
  const value = line.trim();
  return value === '' && defaultValue !== undefined ? defaultValue : value;
}

/**
 * Says why an answer can't be used, before the question is asked again.
 * Fails with `--yes`, which would only give the same answer for ever.
 */
export function refuse(reason: string): void {
  if (autoAccept) throw new CliError(`${reason} (run it without --yes to answer yourself)`);
  console.error(`  ! ${reason}`);
}

export async function askRequired(label: string, defaultValue?: string): Promise<string> {
  for (;;) {
    const value = await ask(label, defaultValue);
    if (value !== '') return value;
    if (autoAccept)
      throw new CliError(`${label}: a value is required and --yes has no default to accept`);
    console.error('  ! a value is required');
  }
}

/** Comma-separated answer as a trimmed list. */
export async function askList(label: string, defaultValue: string[] = []): Promise<string[]> {
  const raw = await ask(label, defaultValue.join(', ') || undefined);
  return raw
    .split(',')
    .map((s) => s.trim())
    .filter(Boolean);
}

export async function askChoice<T extends string>(
  label: string,
  choices: readonly T[],
  defaultValue: T,
): Promise<T> {
  for (;;) {
    const value = (await ask(`${label} [${choices.join('/')}]`, defaultValue)).toLowerCase();
    const match = choices.find((c) => c.toLowerCase() === value);
    if (match) return match;
    refuse(`pick one of ${choices.join(', ')}`);
  }
}

export async function confirm(label: string, defaultValue = true): Promise<boolean> {
  for (;;) {
    const value = (await ask(`${label} [y/n]`, defaultValue ? 'y' : 'n')).toLowerCase();
    if (value === 'y' || value === 'yes') return true;
    if (value === 'n' || value === 'no') return false;
    refuse('answer y or n');
  }
}
