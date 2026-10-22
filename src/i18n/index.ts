// SPDX-License-Identifier: GPL-3.0-or-later
import { flatten, resolveTemplate, translator } from '@solid-primitives/i18n';
import { createMemo, createRoot, createSignal } from 'solid-js';
import de from './de';
import en from './en';
import fr from './fr';

export type Locale = 'en' | 'de' | 'fr';

const dicts = { en, de, fr };

const SUPPORTED_LOCALES: readonly Locale[] = ['en', 'de', 'fr'];

function isLocale(value: string): value is Locale {
  return (SUPPORTED_LOCALES as readonly string[]).includes(value);
}

// The language is fixed per cabinet by `ui.language` in config.yaml (the
// game content is written in one language, so there's no in-launcher
// switcher). English until the config arrives.
export const [locale, setLocale] = createSignal<Locale>('en');

/**
 * Apply the configured `ui.language`. Unknown or malformed codes fall back
 * to English rather than leaving `dicts[locale()]` undefined, which would
 * crash `flatten()`.
 */
export function applyLanguage(code: string): void {
  const normalised = code.trim().toLowerCase();
  setLocale(isLocale(normalised) ? normalised : 'en');
}

// createMemo inside createRoot so SolidJS doesn't warn about orphaned computations.
const flatDict = createRoot(() => createMemo(() => flatten(dicts[locale()] as typeof en)));

export const t = translator(flatDict, resolveTemplate);

// Less-typed variant for dynamic key lookups (countries).
export const tDynamic = t as (key: string) => string | undefined;
