// SPDX-License-Identifier: GPL-3.0-or-later
import { flatten, resolveTemplate, translator } from '@solid-primitives/i18n';
import { createMemo, createRoot, createSignal } from 'solid-js';
import countriesDe from './countries-de';
import countriesEn from './countries-en';
import countriesFr from './countries-fr';
import de from './locales/de.json';
import en from './locales/en.json';
import fr from './locales/fr.json';

export type Locale = 'en' | 'de' | 'fr';

// The UI strings live in `locales/<code>.json` (checked for key and
// placeholder parity by `bun run i18n:check`); the country tables are
// TypeScript so the `countries.<CODE>` keys stay typed.
const dicts = {
  en: { ...en, countries: countriesEn },
  de: { ...de, countries: countriesDe },
  fr: { ...fr, countries: countriesFr },
};

export type Dictionary = typeof dicts.en;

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
const flatDict = createRoot(() => createMemo(() => flatten(dicts[locale()] as Dictionary)));

export const t = translator(flatDict, resolveTemplate);

// Less-typed variant for dynamic key lookups (countries).
export const tDynamic = t as (key: string) => string | undefined;
