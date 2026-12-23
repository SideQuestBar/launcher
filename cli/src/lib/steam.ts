// SPDX-License-Identifier: GPL-3.0-or-later
// Steam store lookups and the heuristics that turn store data into manifest
// defaults. Everything here is a suggestion the user confirms interactively.

import { fetchOk } from './http';

export { USER_AGENT, urlExists } from './http';

export interface SteamCategory {
  id: number;
  description: string;
}

export interface SteamGenre {
  id: string;
  description: string;
}

export interface SteamScreenshot {
  id?: number;
  path_thumbnail?: string;
  path_full: string;
}

export interface SteamAppData {
  name: string;
  developers?: string[];
  publishers?: string[];
  release_date?: { coming_soon?: boolean; date?: string };
  header_image?: string;
  background_raw?: string;
  screenshots?: SteamScreenshot[];
  categories?: SteamCategory[];
  genres?: SteamGenre[];
  short_description?: string;
  about_the_game?: string;
}

type SteamAppResponse = Record<string, { success: boolean; data?: SteamAppData }>;

export function parseAppId(raw: string): number | undefined {
  const trimmed = raw.trim();
  if (/^\d+$/.test(trimmed)) return Number(trimmed);
  const match = /store\.steampowered\.com\/app\/(\d+)/.exec(trimmed);
  return match ? Number(match[1]) : undefined;
}

export async function fetchAppDetails(appId: number): Promise<SteamAppData> {
  const url = `https://store.steampowered.com/api/appdetails?appids=${appId}&l=english`;
  const res = await fetchOk(url).catch((err: Error) => {
    throw new Error(`cannot ask the Steam API: ${err.message}`);
  });
  const payload = (await res.json().catch(() => null)) as SteamAppResponse | null;
  const envelope = payload?.[String(appId)];
  if (!envelope?.success || typeof envelope.data?.name !== 'string')
    throw new Error(
      `Steam API returned no data for app ${appId} - the id may be wrong, region-locked or unreleased`,
    );
  return envelope.data;
}

/**
 * Library artwork Steam hosts for most titles but doesn't list in the API:
 * the 2:3 library capsule makes a far better square tile than the wide
 * header, and the logo is transparent. Each falls back when missing.
 */
export function libraryAssetUrls(appId: number) {
  const base = `https://cdn.cloudflare.steamstatic.com/steam/apps/${appId}`;
  return {
    cover: `${base}/library_600x900_2x.jpg`,
    background: `${base}/library_hero.jpg`,
    logo: `${base}/logo.png`,
  };
}

/** Slug for a package id: `Tony Hawk's Pro Skater™ 4` → `tony-hawks-pro-skater-4`. */
export function slugifyTitle(title: string): string {
  return title
    .replace(/[\u2122\u00ae\u00a9]/g, '')
    .normalize('NFKD')
    .replace(/[̀-ͯ]/g, '')
    .toLowerCase()
    .replace(/['’]/g, '')
    .replace(/&/g, ' and ')
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '');
}

export function releaseYear(raw: string | undefined): string | undefined {
  const m = raw ? /(\d{4})/.exec(raw) : null;
  return m ? m[1] : undefined;
}

export function inferPlayers(categories: SteamCategory[] | undefined): string {
  if (!categories || categories.length === 0) return '1';
  const ids = new Set(categories.map((c) => c.id));
  // Steam category ids: 1 Multi-player, 2 Single-player, 9 Co-op, 24 Shared/Split
  // Screen, 36 Online PvP, 37 Shared/Split Screen PvP, 38 Shared/Split Screen
  // Co-op, 39 LAN PvP, 44 LAN Co-op, 49 PvP.
  const couch = ids.has(37) || ids.has(38) || ids.has(24);
  const coop = ids.has(9) || ids.has(38) || ids.has(44);
  const multi = ids.has(1) || ids.has(36) || ids.has(39) || ids.has(49);
  const single = ids.has(2);
  if (couch) return '1-4';
  if (coop) return '1-2';
  if (multi && single) return '1+';
  if (multi) return '2+';
  return '1';
}

export function inferTags(data: SteamAppData): string[] {
  const tags = new Set<string>();
  for (const g of data.genres ?? []) if (g.description) tags.add(g.description);
  // Categories that read well as tags (co-op, achievements, controller support, ...).
  const tagWorthy = new Set([9, 22, 23, 28, 29, 38, 41, 42, 43]);
  for (const c of data.categories ?? []) {
    if (tagWorthy.has(c.id) && c.description) tags.add(c.description);
  }
  return [...tags];
}

/** The character of a numeric reference like `&#33;`; Unicode ends at U+10FFFF. */
function character(code: number): string {
  return code <= 0x10ffff ? String.fromCodePoint(code) : '';
}

export function stripHtml(html: string): string {
  // Line breaks in the source are not line breaks on the page; only tags are.
  return html
    .replace(/\s*\n\s*/g, ' ')
    .replace(/<br\s*\/?>/gi, '\n')
    .replace(/<\/(?:p|h[1-6]|li|div)>|<hr\s*\/?>/gi, '\n\n')
    .replace(/<[^>]+>/g, '')
    .replace(/&#(\d+);/g, (_, n: string) => character(Number(n)))
    .replace(/&#x([0-9a-f]+);/gi, (_, n: string) => character(Number.parseInt(n, 16)))
    .replace(/&nbsp;/g, ' ')
    .replace(/&amp;/g, '&')
    .replace(/&lt;/g, '<')
    .replace(/&gt;/g, '>')
    .replace(/&quot;/g, '"')
    .replace(/&#39;/g, "'")
    .replace(/[ \t]+/g, ' ')
    .trim();
}

/** 1-3 paragraphs from a store blurb; a single block is split in half by sentence. */
export function splitParagraphs(text: string): string[] {
  const cleaned = stripHtml(text).replace(/\r/g, '');
  const blocks = cleaned
    .split(/\n{2,}/)
    .map((b) => b.replace(/\s+/g, ' ').trim())
    .filter((b) => b.length > 0);
  if (blocks.length >= 2) return blocks.slice(0, 3);

  const single = blocks[0] ?? '';
  if (single.length === 0) return [];
  const sentences = single.match(/[^.!?]+[.!?]+(?:\s|$)/g) ?? [single];
  if (sentences.length <= 2) return [single];
  const mid = Math.ceil(sentences.length / 2);
  const first = sentences.slice(0, mid).join('').trim();
  const second = sentences.slice(mid).join('').trim();
  return second ? [first, second] : [first];
}
