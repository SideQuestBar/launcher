// SPDX-License-Identifier: GPL-3.0-or-later
import fs from 'node:fs';
import os from 'node:os';

const SIGNALS = ['SIGINT', 'SIGTERM', 'SIGHUP'] as const;

/**
 * Has Ctrl+C, `kill` and a closed terminal remove `target`, which is still
 * being written and may be gigabytes. Call what it returns once that is done.
 */
export function removeWhenStopped(target: string): () => void {
  const stop = (signal: NodeJS.Signals) => {
    try {
      fs.rmSync(target, { recursive: true, force: true });
    } finally {
      process.exit(128 + os.constants.signals[signal]);
    }
  };
  for (const signal of SIGNALS) process.on(signal, stop);
  return () => {
    for (const signal of SIGNALS) process.off(signal, stop);
  };
}
