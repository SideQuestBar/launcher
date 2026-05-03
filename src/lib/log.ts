// SPDX-License-Identifier: GPL-3.0-or-later
//! Frontend logging facade.
//!
//! Wraps `@tauri-apps/plugin-log` so the SolidJS code writes through the same
//! pipeline as the Rust backend: log lines are forwarded over IPC to
//! `tauri-plugin-log`, which fans them out to stderr + the configured log
//! file, tagged with `webview` in the `target` field.
//!
//! Outside a Tauri webview (e.g. Vitest, the browser-only dev server) the
//! plugin import is unavailable, so we fall back to `console.*` and skip
//! the IPC roundtrip. This keeps unit tests fast and the browser preview
//! usable without a Tauri shell.

import {
  debug as tauriDebug,
  error as tauriError,
  info as tauriInfo,
  trace as tauriTrace,
  warn as tauriWarn,
} from '@tauri-apps/plugin-log';

type LogFn = (message: string) => void;

const isTauri = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;

function makeLogger(
  tauriFn: (msg: string) => Promise<void>,
  consoleFn: (...args: unknown[]) => void,
): LogFn {
  return (message: string) => {
    if (isTauri) {
      tauriFn(message).catch((e) => consoleFn('log forward failed:', e, message));
    } else {
      consoleFn(message);
    }
  };
}

export const log = {
  trace: makeLogger(tauriTrace, console.debug.bind(console)),
  debug: makeLogger(tauriDebug, console.debug.bind(console)),
  info: makeLogger(tauriInfo, console.info.bind(console)),
  warn: makeLogger(tauriWarn, console.warn.bind(console)),
  error: makeLogger(tauriError, console.error.bind(console)),
};

/**
 * Convenience for the `.catch(err => log.error('… failed:', err))` idiom
 * that's repeated across the codebase. Logs `prefix` along with the error's
 * message, falling back to `String(err)` when it isn't an Error instance.
 */
export function logError(prefix: string, err: unknown): void {
  const detail = err instanceof Error ? `${err.message}` : String(err);
  log.error(`${prefix}: ${detail}`);
}
