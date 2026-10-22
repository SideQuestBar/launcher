// SPDX-License-Identifier: GPL-3.0-or-later
import { tDynamic } from '../i18n';

const SUBDIVISION_FLAGS: Record<string, string> = {
  ENG: '\u{1F3F4}\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}',
  SCT: '\u{1F3F4}\u{E0067}\u{E0062}\u{E0073}\u{E0063}\u{E0074}\u{E007F}',
  WAL: '\u{1F3F4}\u{E0067}\u{E0062}\u{E0077}\u{E006C}\u{E0073}\u{E007F}',
};

function codeToFlag(code: string): string {
  return [...code.toUpperCase()]
    .map((c) => String.fromCodePoint(0x1f1e6 - 65 + c.charCodeAt(0)))
    .join('');
}

/**
 * Resolves a game's `country` field to a localised display name and a flag
 * emoji. Two-letter ISO 3166-1 alpha-2 codes get the regional-indicator
 * flag; UK subdivisions (ENG/SCT/WAL) get hand-crafted tag-sequence flags.
 * Anything that doesn't resolve through the i18n country table falls back
 * to the raw input with no flag - keeps display non-broken for typos.
 */
export function resolveCountry(value: string): { name: string; flag: string } {
  const upper = value.trim().toUpperCase();
  const name = tDynamic(`countries.${upper}`);
  if (!name) return { name: value, flag: '' };
  if (SUBDIVISION_FLAGS[upper]) return { name, flag: SUBDIVISION_FLAGS[upper] };
  if (upper.length === 2) return { name, flag: codeToFlag(upper) };
  return { name, flag: '' };
}

/**
 * Display string for a game's `country` list: each entry resolved through
 * {@link resolveCountry} ("Canada 🇨🇦"), joined with " · ". Empty list → "".
 */
export function formatCountries(values: string[]): string {
  return values
    .map((v) => {
      const c = resolveCountry(v);
      return c.flag ? `${c.name} ${c.flag}` : c.name;
    })
    .join(' · ');
}
