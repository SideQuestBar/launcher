// SPDX-License-Identifier: GPL-3.0-or-later
import { logError } from './log';

export interface LibraryReloader {
  /** A `library_changed` event arrived. */
  request: () => void;
  /** The launcher's first load is done: requests made meanwhile run now. */
  start: () => void;
}

/**
 * Runs `load` for `library_changed` events, one at a time. A request during
 * a load runs it once more afterwards: the load fetches the library as it is
 * by then, so further requests add nothing. Requests before `start()` wait
 * for the first load, which may have fetched the library before the change.
 */
export function createLibraryReloader(load: () => Promise<void>): LibraryReloader {
  let started = false;
  let running = false;
  let pending = false;

  const run = async () => {
    running = true;
    while (pending) {
      pending = false;
      try {
        await load();
      } catch (err) {
        logError('Library reload failed', err);
      }
    }
    running = false;
  };

  return {
    request() {
      pending = true;
      if (started && !running) void run();
    },
    start() {
      started = true;
      if (pending && !running) void run();
    },
  };
}
