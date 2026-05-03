// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-41 - useHelpContent. The shared help-markdown source behind both help
// surfaces (settings menu + in-game menu fallback): fetches per locale, renders
// through the sanitizer, and survives a backend failure.

import { invoke } from '@tauri-apps/api/core';
import { createRoot } from 'solid-js';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { setLocale } from '../i18n';
import { logError } from '../lib/log';
import { useHelpContent } from './useHelpContent';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
vi.mock('../lib/log', () => ({
  log: { info: vi.fn(), warn: vi.fn(), error: vi.fn(), debug: vi.fn() },
  logError: vi.fn(),
}));

const flush = () => new Promise((r) => setTimeout(r, 0));

beforeEach(() => {
  vi.clearAllMocks();
  setLocale('en');
});

afterEach(() => {
  setLocale('en');
});

describe('useHelpContent', () => {
  it('fetches the help page for the current locale and renders it', async () => {
    vi.mocked(invoke).mockResolvedValue('# Hello');

    await createRoot(async (dispose) => {
      const html = useHelpContent();
      await flush();
      expect(invoke).toHaveBeenCalledWith('get_help_content', { locale: 'en' });
      expect(html()).toContain('<h1>Hello</h1>');
      dispose();
    });
  });

  it('re-fetches when the locale changes', async () => {
    vi.mocked(invoke).mockImplementation(async (_cmd, args) => {
      const locale = (args as Record<string, unknown> | undefined)?.locale;
      return `# ${String(locale)}`;
    });

    await createRoot(async (dispose) => {
      const html = useHelpContent();
      await flush();
      expect(html()).toContain('<h1>en</h1>');

      setLocale('de');
      await flush();
      expect(invoke).toHaveBeenCalledWith('get_help_content', { locale: 'de' });
      expect(html()).toContain('<h1>de</h1>');
      dispose();
    });
  });

  it('logs and keeps the previous content when the backend fails', async () => {
    vi.mocked(invoke).mockRejectedValue(new Error('nope'));

    await createRoot(async (dispose) => {
      const html = useHelpContent();
      await flush();
      expect(html()).toBe('');
      expect(logError).toHaveBeenCalledWith('get_help_content failed', expect.any(Error));
      dispose();
    });
  });

  it('sanitizes the markdown it renders', async () => {
    vi.mocked(invoke).mockResolvedValue('<img src=x onerror="alert(1)">');

    await createRoot(async (dispose) => {
      const html = useHelpContent();
      await flush();
      expect(html()).not.toContain('onerror');
      dispose();
    });
  });
});
