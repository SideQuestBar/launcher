// SPDX-License-Identifier: GPL-3.0-or-later
// Terminal output helpers. Colours only on a TTY and never under NO_COLOR.

type Tone = 'green' | 'red' | 'yellow' | 'dim';

const RESET = '\x1b[0m';

function coloursEnabled(): boolean {
  return Boolean(process.stdout.isTTY) && !process.env.NO_COLOR && Bun.enableANSIColors;
}

export function paint(text: string, tone: Tone): string {
  if (!coloursEnabled()) return text;
  const code = tone === 'dim' ? '\x1b[2m' : (Bun.color(tone, 'ansi') ?? '');
  return `${code}${text}${RESET}`;
}

export function info(message: string): void {
  console.log(message);
}

export function warn(message: string): void {
  console.error(paint(message, 'yellow'));
}

export function error(message: string): void {
  console.error(paint(message, 'red'));
}

/** A failure with its own exit code: 2 also has `main` print the command's usage. */
export class CliError extends Error {
  constructor(
    message: string,
    public readonly exitCode = 1,
  ) {
    super(message);
  }
}

export function fail(message: string): never {
  throw new CliError(message);
}

export function usage(message: string): never {
  throw new CliError(message, 2);
}
