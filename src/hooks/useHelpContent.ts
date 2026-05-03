// SPDX-License-Identifier: GPL-3.0-or-later
import { invoke } from '@tauri-apps/api/core';
import { type Accessor, createEffect, createSignal } from 'solid-js';
import { locale as currentLocale } from '../i18n';
import { logError } from '../lib/log';
import { renderMarkdown } from '../lib/markdown';

/**
 * Sanitized HTML for the general help page.
 *
 * Re-fetches on every locale change: `get_help_content` resolves
 * `help-<locale>.md` per request (falling back to `help.md` for a missing
 * translation), so a language switch has to re-ask the backend rather than
 * re-render what it already has. Both help surfaces - the settings menu and
 * the in-game menu's fallback - share this so they can't drift apart.
 */
export function useHelpContent(): Accessor<string> {
  const [html, setHtml] = createSignal('');

  createEffect(() => {
    const loc = currentLocale();
    invoke<string>('get_help_content', { locale: loc })
      .then((md) => setHtml(renderMarkdown(md)))
      .catch((err) => logError('get_help_content failed', err));
  });

  return html;
}
