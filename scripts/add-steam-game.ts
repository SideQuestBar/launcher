#!/usr/bin/env bun
// SPDX-License-Identifier: GPL-3.0-or-later
/**
 * Interactive helper that fetches a Steam game's metadata via the public
 * `appdetails` endpoint and scaffolds a game package (docs/game-packages.md):
 * `<games-dir>/<id>/manifest.yaml` plus cover.jpg, background.jpg and
 * screenshots/<n>.jpg downloaded from Steam. Add the id to a category in
 * config.yaml afterwards.
 *
 * Usage:  bun run scripts/add-steam-game.ts [--games-dir <dir>]
 *
 * The games dir defaults to `./games` when `./config.yaml` exists in the
 * working directory, otherwise the launcher's app data `games/` folder.
 */

import { createInterface, type Interface as ReadlineInterface } from 'node:readline';
import { stdin as input, stdout as output } from 'node:process';
import { join, resolve } from 'node:path';
import { existsSync, mkdirSync, writeFileSync } from 'node:fs';
import { defaultGamesDir, formatReport, validatePackage } from './lib/game-package';

interface SteamCategory {
  id: number;
  description: string;
}

interface SteamGenre {
  id: string;
  description: string;
}

interface SteamScreenshot {
  id?: number;
  path_thumbnail?: string;
  path_full: string;
}

interface SteamMovie {
  id: number;
}

interface SteamReleaseDate {
  coming_soon?: boolean;
  date?: string;
}

interface SteamAppData {
  name: string;
  developers?: string[];
  publishers?: string[];
  release_date?: SteamReleaseDate;
  header_image?: string;
  background_raw?: string;
  screenshots?: SteamScreenshot[];
  movies?: SteamMovie[];
  categories?: SteamCategory[];
  genres?: SteamGenre[];
  short_description?: string;
  about_the_game?: string;
}

interface SteamAppEnvelope {
  success: boolean;
  data?: SteamAppData;
}

type SteamAppResponse = Record<string, SteamAppEnvelope>;

const rl: ReadlineInterface = createInterface({ input, output, terminal: false });

const pendingLines: string[] = [];
const waiters: Array<(line: string) => void> = [];
let inputClosed = false;

rl.on('line', (line) => {
  const waiter = waiters.shift();
  if (waiter) waiter(line);
  else pendingLines.push(line);
});

rl.on('close', () => {
  inputClosed = true;
  while (waiters.length > 0) {
    const waiter = waiters.shift();
    if (waiter) waiter('');
  }
});

function question(prompt: string): Promise<string> {
  output.write(prompt);
  return new Promise((resolve) => {
    const next = pendingLines.shift();
    if (next !== undefined) {
      resolve(next);
    } else if (inputClosed) {
      resolve('');
    } else {
      waiters.push(resolve);
    }
  });
}

async function ask(prompt: string, defaultValue?: string): Promise<string> {
  const suffix = defaultValue !== undefined && defaultValue !== ''
    ? ` (${defaultValue})`
    : '';
  const answer = (await question(`${prompt}${suffix}: `)).trim();
  if (answer === '' && defaultValue !== undefined) return defaultValue;
  return answer;
}

async function askRequired(prompt: string, defaultValue?: string): Promise<string> {
  for (;;) {
    const value = await ask(prompt, defaultValue);
    if (value !== '') return value;
    console.error('  ! value is required');
  }
}

function parseAppId(raw: string): number | null {
  const trimmed = raw.trim();
  if (/^\d+$/.test(trimmed)) return Number(trimmed);
  const match = trimmed.match(/store\.steampowered\.com\/app\/(\d+)/);
  if (match) return Number(match[1]);
  return null;
}

function slugify(title: string): string {
  return title
    .normalize('NFKD')
    .replace(/[̀-ͯ]/g, '')
    .toLowerCase()
    .replace(/['']/g, '')
    .replace(/&/g, ' and ')
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '');
}

function parseSteamDate(raw: string | undefined): string | null {
  if (!raw) return null;
  const m = raw.match(/(\d{4})/);
  return m ? m[1] : null;
}

function inferPlayers(categories: SteamCategory[] | undefined): string {
  if (!categories || categories.length === 0) return '1';
  const ids = new Set(categories.map((c) => c.id));
  // Steam category IDs: 1 = Multi-player, 2 = Single-player, 9 = Co-op,
  // 36 = Online PvP, 37 = Shared/Split Screen PvP, 38 = Shared/Split Screen Co-op,
  // 39 = LAN PvP, 44 = LAN Co-op, 49 = PvP, 24 = Shared/Split Screen.
  const couch = ids.has(37) || ids.has(38) || ids.has(24);
  const coop = ids.has(9) || ids.has(38) || ids.has(44);
  const multi = ids.has(1) || ids.has(36) || ids.has(39) || ids.has(49);
  const single = ids.has(2);

  if (couch && coop) return '1-4';
  if (coop) return '1-2';
  if (couch) return '1-4';
  if (multi && single) return '1+';
  if (multi) return '2+';
  return '1';
}

function inferTags(data: SteamAppData): string[] {
  const tags = new Set<string>();
  for (const g of data.genres ?? []) {
    if (g.description) tags.add(g.description);
  }
  // A small selection of categories that read well as tags.
  const tagWorthyCategoryIds = new Set([9, 22, 23, 28, 29, 38, 41, 42, 43]);
  for (const c of data.categories ?? []) {
    if (tagWorthyCategoryIds.has(c.id) && c.description) tags.add(c.description);
  }
  return [...tags];
}

function stripHtml(html: string): string {
  return html
    .replace(/<br\s*\/?>/gi, '\n')
    .replace(/<\/p>/gi, '\n\n')
    .replace(/<[^>]+>/g, '')
    .replace(/&nbsp;/g, ' ')
    .replace(/&amp;/g, '&')
    .replace(/&lt;/g, '<')
    .replace(/&gt;/g, '>')
    .replace(/&quot;/g, '"')
    .replace(/&#39;/g, "'")
    .replace(/[ \t]+/g, ' ')
    .trim();
}

function splitParagraphs(text: string): string[] {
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

const NEEDS_QUOTE = /[:#&*!|>'"%@`,?{}\[\]\-]|[\n\r\t]|^\s|\s$|^\d/;

/**
 * Escape the body of a YAML double-quoted scalar. Steam blurbs routinely
 * contain quoted phrases (stripHtml decodes `&quot;` back to a real `"`),
 * which would otherwise terminate the scalar early and break the paste.
 * Backslashes are doubled first so the escapes we add afterwards survive.
 */
function yamlEscape(value: string): string {
  return value
    .replace(/\\/g, '\\\\')
    .replace(/"/g, '\\"')
    .replace(/\r/g, '\\r')
    .replace(/\n/g, '\\n')
    .replace(/\t/g, '\\t');
}

function yamlString(value: string): string {
  if (value === '') return '""';
  if (NEEDS_QUOTE.test(value) || /^(true|false|null|yes|no|on|off)$/i.test(value)) {
    return `"${yamlEscape(value)}"`;
  }
  return value;
}

function yamlInlineList(values: string[]): string {
  return `[${values.map((v) => yamlString(v)).join(', ')}]`;
}

function wrapParagraph(text: string, indent: string, width: number): string[] {
  const words = text.split(/\s+/);
  const lines: string[] = [];
  let current = '';
  const limit = width - indent.length;
  for (const word of words) {
    if (current === '') {
      current = word;
    } else if ((current + ' ' + word).length > limit) {
      lines.push(current);
      current = word;
    } else {
      current += ' ' + word;
    }
  }
  if (current) lines.push(current);
  return lines.map((l, i) => (i === 0 ? l : indent + l));
}

function fileExtFromUrl(url: string): string {
  const m = url.match(/\.([a-z0-9]+)(?:[?#]|$)/i);
  return m ? m[1].toLowerCase() : 'jpg';
}

async function downloadFile(url: string, destPath: string): Promise<void> {
  const res = await fetch(url, { headers: { 'User-Agent': 'sidequest-launcher/add-steam-game' } });
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  await Bun.write(destPath, await res.arrayBuffer());
}

interface Manifest {
  title: string;
  developer: string;
  publisher?: string;
  players: string;
  country: string;
  releaseDate: string;
  tags: string[];
  qrUrl: string;
  qrLabel: string;
  appId: number;
  description: string[];
}

function renderManifest(m: Manifest, todayIso: string): string {
  const lines: string[] = [];
  lines.push(`# Generated by scripts/add-steam-game.ts on ${todayIso}`);
  lines.push('# Format reference: docs/game-packages.md');
  lines.push(`title: ${yamlString(m.title)}`);
  lines.push(`developer: ${yamlString(m.developer)}`);
  if (m.publisher) lines.push(`publisher: ${yamlString(m.publisher)}`);
  lines.push(`players: ${yamlString(m.players)}`);
  lines.push(`country: [${m.country}]`);
  lines.push(`releaseDate: ${yamlString(m.releaseDate)}`);
  if (m.tags.length > 0) lines.push(`tags: ${yamlInlineList(m.tags)}`);
  lines.push(`qrUrl: ${yamlString(m.qrUrl)}`);
  if (m.qrLabel) lines.push(`qrLabel: ${yamlString(m.qrLabel)}`);
  if (m.description.length > 0) {
    // A literal block keeps quotes and colons from the store blurb safe
    // without any escaping; a blank line separates paragraphs.
    lines.push('description: |');
    m.description.forEach((para, i) => {
      if (i > 0) lines.push('');
      for (const l of wrapParagraph(para, '', 86)) lines.push(`  ${l}`);
    });
  }
  lines.push('launchers:');
  lines.push('  - label: Play');
  lines.push('    type: steam');
  lines.push(`    appId: ${m.appId}`);
  lines.push('# controllerLayout:      # optional - shown in the in-game Help');
  lines.push('#   a: Jump');
  lines.push('#   menu: Pause');
  return `${lines.join('\n')}\n`;
}

function gamesDirFromArgs(argv: string[]): string {
  const i = argv.indexOf('--games-dir');
  return resolve(i >= 0 && argv[i + 1] ? argv[i + 1] : defaultGamesDir());
}

async function main(): Promise<void> {
  const gamesDir = gamesDirFromArgs(process.argv.slice(2));
  const rawId = await askRequired('Steam app ID or store URL');
  const appId = parseAppId(rawId);
  if (appId === null) {
    console.error(`Could not extract a numeric Steam app ID from "${rawId}".`);
    rl.close();
    process.exit(1);
  }

  console.log(`Fetching metadata for app ${appId}…`);
  const url = `https://store.steampowered.com/api/appdetails?appids=${appId}&l=english`;
  let payload: SteamAppResponse;
  try {
    const res = await fetch(url, {
      headers: { 'User-Agent': 'sidequest-launcher/add-steam-game' },
    });
    if (!res.ok) {
      console.error(`Steam API returned HTTP ${res.status}`);
      rl.close();
      process.exit(1);
    }
    payload = (await res.json()) as SteamAppResponse;
  } catch (err) {
    console.error(`Failed to reach Steam API: ${err instanceof Error ? err.message : err}`);
    rl.close();
    process.exit(1);
  }

  const envelope = payload[String(appId)];
  if (!envelope || envelope.success !== true || !envelope.data) {
    console.error(
      `Steam API returned no data for app ${appId} - the ID may be wrong, region-locked, or unreleased.`,
    );
    rl.close();
    process.exit(1);
  }
  const data = envelope.data;

  console.log(`\nFound: ${data.name}\n`);

  const title = await askRequired('title', data.name);
  let id = '';
  while (id === '') {
    id = await askRequired('id (package folder name, kebab-case)', slugify(title));
    if (existsSync(join(gamesDir, id, 'manifest.yaml'))) {
      console.error(`  ! ${join(gamesDir, id)} already has a manifest - pick another id`);
      id = '';
    }
  }

  const developer = await askRequired(
    'developer',
    (data.developers ?? []).join(', ') || 'Unknown',
  );
  const publisherInput = await ask(
    'publisher (leave blank to omit)',
    (data.publishers ?? []).join(', ') || developer,
  );
  const publisher = publisherInput || undefined;

  const releaseDate = await askRequired(
    'releaseDate (year or any string, e.g. 2018 or TBA)',
    parseSteamDate(data.release_date?.date) ?? '',
  );

  const players = await askRequired('players', inferPlayers(data.categories));

  let country = '';
  while (country === '') {
    country = (await ask('country (ISO 3166-1 alpha-2, comma-separated, e.g. US or CA, FR)'))
      .toUpperCase()
      .split(',')
      .map((c) => c.trim())
      .filter(Boolean)
      .join(', ');
    if (!/^[A-Z]{2}(, [A-Z]{2})*$/.test(country)) {
      console.error('  ! each code must be exactly 2 letters');
      country = '';
    }
  }

  const inferredTags = inferTags(data);
  const tagsRaw = await ask('tags (comma-separated)', inferredTags.join(', '));
  const tags = tagsRaw
    .split(',')
    .map((t) => t.trim())
    .filter((t) => t.length > 0);

  const coverUrl = await askRequired('cover image URL', data.header_image ?? '');
  const backgroundUrl = await ask(
    'background image URL (blank to skip)',
    data.background_raw ?? data.screenshots?.[0]?.path_full ?? '',
  );

  const allShots = (data.screenshots ?? []).map((s) => s.path_full).filter(Boolean);
  const defaultCount = Math.min(6, allShots.length);
  const countAnswer = await ask(
    `screenshots - how many to download (0-${allShots.length})`,
    String(defaultCount),
  );
  const count = Math.max(0, Math.min(allShots.length, Number.parseInt(countAnswer, 10) || 0));
  const screenshotUrls = allShots.slice(0, count);

  const qrUrl = await askRequired('qrUrl', `https://store.steampowered.com/app/${appId}/`);
  const qrLabel = await ask('qrLabel', 'Get it on Steam');

  const descSource = data.about_the_game ?? data.short_description ?? '';
  const description = splitParagraphs(descSource);

  rl.close();

  const gameDir = join(gamesDir, id);
  mkdirSync(join(gameDir, 'screenshots'), { recursive: true });

  const download = async (label: string, from: string, to: string) => {
    process.stdout.write(`Downloading ${label}… `);
    try {
      await downloadFile(from, join(gameDir, to));
      console.log('done');
    } catch (err) {
      console.log(`FAILED (${err instanceof Error ? err.message : err})`);
    }
  };

  await download('cover', coverUrl, `cover.${fileExtFromUrl(coverUrl)}`);
  if (backgroundUrl) {
    await download('background', backgroundUrl, `background.${fileExtFromUrl(backgroundUrl)}`);
  }
  for (let i = 0; i < screenshotUrls.length; i++) {
    const shot = screenshotUrls[i];
    await download(
      `screenshot ${i + 1}/${screenshotUrls.length}`,
      shot,
      `screenshots/${i + 1}.${fileExtFromUrl(shot)}`,
    );
  }

  const today = new Date().toISOString().slice(0, 10);
  writeFileSync(
    join(gameDir, 'manifest.yaml'),
    renderManifest(
      {
        title,
        developer,
        publisher,
        players,
        country,
        releaseDate,
        tags,
        qrUrl,
        qrLabel,
        appId,
        description,
      },
      today,
    ),
  );

  console.log(`\n${formatReport(validatePackage(gameDir))}\n`);
  console.log('NOTE: the cover is the Steam header (a wide banner) - it is shown cropped to a');
  console.log('square; replace cover.jpg with a square crop for best results.\n');
  console.log(`Add '${id}' to a category in config.yaml to show it in the carousel:\n`);
  console.log(`categories:\n  - label: ...\n    games: [..., ${id}]\n`);
}

main().catch((err) => {
  console.error(err);
  rl.close();
  process.exit(1);
});
