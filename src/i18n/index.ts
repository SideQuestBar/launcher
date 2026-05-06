// SPDX-License-Identifier: GPL-3.0-or-later
import { flatten, resolveTemplate, translator } from '@solid-primitives/i18n';
import { createMemo, createRoot, createSignal } from 'solid-js';
import de from './de';
import en from './en';
import fr from './fr';

export type Locale = 'en' | 'de' | 'fr';

const dicts = { en, de, fr };

const savedLocale = (localStorage.getItem('lang') as Locale | null) ?? 'en';

export const [locale, setLocale] = createSignal<Locale>(savedLocale);

// createMemo inside createRoot so SolidJS doesn't warn about orphaned computations.
const flatDict = createRoot(() =>
  createMemo(() => flatten(dicts[locale()] as typeof en)),
);

export const t = translator(flatDict, resolveTemplate);

// Less-typed variant for dynamic key lookups (countries).
export const tDynamic = t as (key: string) => string | undefined;
