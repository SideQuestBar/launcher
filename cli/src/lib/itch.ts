// SPDX-License-Identifier: GPL-3.0-or-later
// itch.io game-page lookups. itch has no metadata API without an account
// key, but every game page serves `<page>/data.json` (title, authors, tags,
// cover) and the HTML carries the rest: the "More information" panel, the
// description, the full-size screenshots and the list of downloads. Parsing
// is deliberately loose - whatever it misses, the user fixes at the prompt.

import type { Download } from './download';
import { fetchOk } from './http';
import { releaseYear, stripHtml } from './steam';

export interface ItchPage {
  user: string;
  slug: string;
  url: string;
}

interface ItchData {
  title?: string;
  authors?: { name: string; url?: string }[];
  tags?: string[];
  cover_image?: string;
  screenshots?: string[];
  errors?: string[];
}

/** Label → values of the "More information" table, e.g. `Platforms: [Windows, Linux]`. */
export type InfoPanel = Record<string, string[]>;

export interface ItchUpload {
  name: string;
  size?: string;
}

export interface ItchGame {
  page: ItchPage;
  title: string;
  authors: string[];
  tags: string[];
  cover?: string;
  screenshots: string[];
  descriptionHtml: string;
  panel: InfoPanel;
  uploads: ItchUpload[];
}

/** `https://studio.itch.io/game`, with or without scheme, trailing path or query. */
export function parseItchUrl(raw: string): ItchPage | undefined {
  const m =
    /^(?:https?:\/\/)?([a-z0-9][a-z0-9-]*)\.itch\.io\/([a-z0-9][a-z0-9_-]*)(?:[/?#]|$)/i.exec(
      raw.trim(),
    );
  if (!m) return undefined;
  const user = m[1].toLowerCase();
  const slug = m[2].toLowerCase();
  if (user === 'www') return undefined;
  return { user, slug, url: `https://${user}.itch.io/${slug}` };
}

export function isGifUrl(url: string): boolean {
  try {
    return new URL(url).pathname.toLowerCase().endsWith('.gif');
  } catch {
    return /\.gif$/i.test(url);
  }
}

export function parseInfoPanel(html: string): InfoPanel {
  const panel: InfoPanel = {};
  // itch renders attributes in varying order, so never anchor on `class` being first.
  const table = /<div\b[^>]*class="game_info_panel_widget[^"]*"[^>]*>[\s\S]*?<\/table>/.exec(
    html,
  )?.[0];
  if (!table) return panel;
  for (const row of table.matchAll(
    /<tr>\s*<td>([\s\S]*?)<\/td>\s*<td>([\s\S]*?)<\/td>\s*<\/tr>/g,
  )) {
    const label = stripHtml(row[1]);
    if (!label || label === 'Rating') continue;
    // Dates are shown relative ("3 days ago") with the absolute one in the title.
    const cell = row[2].replace(/<abbr[^>]*title="([^"]*)"[^>]*>[\s\S]*?<\/abbr>/g, '$1');
    const links = [...cell.matchAll(/<a\b[^>]*>([\s\S]*?)<\/a>/g)].map((m) => stripHtml(m[1]));
    const values = (links.length > 0 ? links : [stripHtml(cell)]).filter(Boolean);
    if (values.length > 0) panel[label] = values;
  }
  return panel;
}

/** Inner HTML of the author-written description block. */
export function extractDescription(html: string): string {
  const start = html.indexOf('<div class="formatted_description');
  if (start < 0) return '';
  const open = html.indexOf('>', start) + 1;
  const tags = /<\/?div\b/g;
  tags.lastIndex = open;
  let depth = 1;
  for (let m = tags.exec(html); m; m = tags.exec(html)) {
    depth += m[0] === '</div' ? -1 : 1;
    if (depth === 0) return html.slice(open, m.index);
  }
  return html.slice(open);
}

export function extractCover(html: string): string | undefined {
  return /<meta\b(?=[^>]*property="og:image")[^>]*content="([^"]+)"/.exec(html)?.[1];
}

/** Full-size screenshot URLs (the lightbox links), in page order. */
export function extractScreenshots(html: string): string[] {
  const list = /<div class="screenshot_list">([\s\S]*?)<\/div>/.exec(html)?.[1] ?? '';
  return [...list.matchAll(/<a\b[^>]*href="([^"]+)"/g)].map((m) => m[1]);
}

export function extractUploads(html: string): ItchUpload[] {
  return [...html.matchAll(/<div class="upload_name">([\s\S]*?)<\/div>/g)].flatMap((m) => {
    const name = /<strong\b[^>]*class="name"[^>]*>([\s\S]*?)<\/strong>/.exec(m[1])?.[1];
    if (!name) return [];
    const size = /class="file_size"><span>([^<]*)</.exec(m[1])?.[1];
    return [{ name: stripHtml(name), size: size?.trim() || undefined }];
  });
}

export async function fetchItchGame(page: ItchPage): Promise<ItchGame> {
  const data = (await fetchOk(`${page.url}/data.json`)
    .then((res) => res.json())
    .catch(() => ({ errors: ['unreachable'] }))) as ItchData | null;
  if (data?.errors || typeof data?.title !== 'string')
    throw new Error(
      `itch.io has no public game page at ${page.url} (${data?.errors?.join(', ') ?? 'no title'})`,
    );
  const html = await fetchOk(page.url).then((res) => res.text());
  const panel = parseInfoPanel(html);
  return {
    page,
    title: stripHtml(data.title),
    authors: (data.authors ?? []).map((a) => a.name).filter(Boolean),
    tags: inferItchTags(panel, data.tags ?? []),
    cover: extractCover(html) ?? data.cover_image,
    screenshots: extractScreenshots(html),
    descriptionHtml: extractDescription(html),
    panel,
    uploads: extractUploads(html),
  };
}

function titleCase(slug: string): string {
  return slug.replace(/-/g, ' ').replace(/\b[a-z]/g, (c) => c.toUpperCase());
}

/** Genre first, then the page's tags; falls back to data.json's slugs. */
export function inferItchTags(panel: InfoPanel, slugs: string[]): string[] {
  const seen = new Set<string>();
  const tags: string[] = [];
  const candidates = [...(panel.Genre ?? []), ...(panel.Tags ?? [])];
  for (const tag of candidates.length > 0 ? candidates : slugs.map(titleCase)) {
    const key = tag.toLowerCase();
    if (seen.has(key)) continue;
    seen.add(key);
    tags.push(tag);
  }
  return tags;
}

export function inferItchPlayers(panel: InfoPanel): string {
  const count = panel['Player count']?.[0]?.replace(/\s+/g, '');
  if (count && /^\d+(?:-\d+|\+)?$/.test(count)) return count;
  const multiplayer = (panel.Multiplayer ?? []).join(' ').toLowerCase();
  if (multiplayer.includes('local')) return '1-4';
  if (multiplayer) return '1+';
  return '1';
}

export function inferItchReleaseYear(panel: InfoPanel): string | undefined {
  return releaseYear(panel['Release date']?.[0]) ?? releaseYear(panel.Published?.[0]);
}

/** Platforms with a download the launcher could run (not HTML5 / mobile). */
export function desktopPlatforms(panel: InfoPanel): string[] {
  return (panel.Platforms ?? []).filter((p) => /windows|linux|macos/i.test(p));
}

export interface ItchPlan {
  plan: Download[];
  notes: string[];
}

/**
 * itch has no hero/logo art and covers are often animated GIFs, which the
 * launcher cannot show: the cover falls back to the first still screenshot,
 * which also serves as the background.
 */
export function planItchDownloads(game: ItchGame, screenshotCount: number): ItchPlan {
  const plan: Download[] = [];
  const notes: string[] = [];
  const stills = game.screenshots.filter((url) => !isGifUrl(url));
  const skipped = game.screenshots.length - stills.length;

  if (game.cover && !isGifUrl(game.cover)) {
    plan.push({ label: 'cover', url: game.cover, stem: 'cover' });
  } else if (stills[0]) {
    plan.push({ label: 'cover (first screenshot)', url: stills[0], stem: 'cover' });
    notes.push(
      game.cover
        ? 'The itch.io cover is an animated GIF, which the launcher cannot show; the first'
        : 'The page has no cover image; the first',
    );
    notes[notes.length - 1] +=
      ' screenshot was used instead - replace cover.* with a square still.';
  } else {
    notes.push('No usable cover or screenshot found - add cover.jpg by hand.');
  }
  if (stills[0]) plan.push({ label: 'background', url: stills[0], stem: 'background' });
  stills.slice(0, screenshotCount).forEach((url, i) => {
    plan.push({ label: `screenshot ${i + 1}`, url, stem: `screenshots/${i + 1}` });
  });
  if (skipped > 0)
    notes.push(
      `${skipped} animated GIF screenshot${skipped === 1 ? ' was' : 's were'} skipped - the launcher needs JPEG, PNG or WebP.`,
    );
  return { plan, notes };
}
