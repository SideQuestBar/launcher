// SPDX-License-Identifier: GPL-3.0-or-later
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

// UNIT-F-*: the log facade must fall back to console.* when running outside
// a Tauri webview (happy-dom in the test suite). The Tauri plugin import is
// mocked so we don't accidentally hit the IPC layer.
vi.mock('@tauri-apps/plugin-log', () => ({
  trace: vi.fn().mockResolvedValue(undefined),
  debug: vi.fn().mockResolvedValue(undefined),
  info: vi.fn().mockResolvedValue(undefined),
  warn: vi.fn().mockResolvedValue(undefined),
  error: vi.fn().mockResolvedValue(undefined),
}));

describe('frontend log facade', () => {
  let infoSpy: ReturnType<typeof vi.spyOn>;
  let warnSpy: ReturnType<typeof vi.spyOn>;
  let errorSpy: ReturnType<typeof vi.spyOn>;

  beforeEach(() => {
    infoSpy = vi.spyOn(console, 'info').mockImplementation(() => {});
    warnSpy = vi.spyOn(console, 'warn').mockImplementation(() => {});
    errorSpy = vi.spyOn(console, 'error').mockImplementation(() => {});
  });

  afterEach(() => {
    infoSpy.mockRestore();
    warnSpy.mockRestore();
    errorSpy.mockRestore();
    vi.resetModules();
  });

  it('falls back to console.info outside Tauri', async () => {
    const { log } = await import('./log');
    log.info('hello');
    expect(infoSpy).toHaveBeenCalledWith('hello');
  });

  it('falls back to console.warn for warn()', async () => {
    const { log } = await import('./log');
    log.warn('careful');
    expect(warnSpy).toHaveBeenCalledWith('careful');
  });

  it('logError formats Error.message', async () => {
    const { logError } = await import('./log');
    logError('boom', new Error('out of cheese'));
    expect(errorSpy).toHaveBeenCalledWith('boom: out of cheese');
  });

  it('logError names the kind and message of a command error', async () => {
    const { logError } = await import('./log');
    logError('launch_game failed', { kind: 'gameNotFound', message: 'celeste' });
    logError('launch_game failed', { kind: 'alreadyRunning' });
    expect(errorSpy).toHaveBeenNthCalledWith(1, 'launch_game failed: gameNotFound: celeste');
    expect(errorSpy).toHaveBeenNthCalledWith(2, 'launch_game failed: alreadyRunning');
  });

  it('logError never logs "[object Object]"', async () => {
    const { logError } = await import('./log');
    logError('boom', { code: 42 });
    logError('boom', 'plain');
    expect(errorSpy).toHaveBeenNthCalledWith(1, 'boom: {"code":42}');
    expect(errorSpy).toHaveBeenNthCalledWith(2, 'boom: plain');
  });
});
