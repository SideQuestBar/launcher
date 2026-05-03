// SPDX-License-Identifier: GPL-3.0-or-later
import fs from 'node:fs';
import path from 'node:path';
import { parseArgs } from 'node:util';
import { type Download, downloadAll } from '../lib/download';
import { acceptDefaults, ask, askList, askRequired } from '../lib/prompt';
import {
  fetchAppDetails,
  inferPlayers,
  inferTags,
  libraryAssetUrls,
  parseAppId,
  releaseYear,
  type SteamAppData,
  slugifyTitle,
  splitParagraphs,
  urlExists,
} from '../lib/steam';
import { fail, info, usage } from '../lib/ui';
import { askCountries, askGameId } from './new';
import { askScreenshotCount, finishScaffold, resolveOutDir } from './scaffold';

export const STEAM_USAGE = `Usage: side-launcher-cli steam [app-id | store-url] [options]

Scaffolds a package from the Steam store: manifest.yaml with a steam launch
option, the library cover, background, logo and screenshots. Every value is
offered as a default you can change. Images keep the format Steam serves
(JPEG or PNG) under the launcher's conventional names.

  --out <dir>          parent folder for the package (default: ./games next
                       to a ./config.yaml, else the current directory)
  --yes                accept every default without asking`;

export async function planDownloads(
  appId: number,
  data: SteamAppData,
  screenshotCount: number,
): Promise<Download[]> {
  const library = libraryAssetUrls(appId);
  const plan: Download[] = [];
  const cover = (await urlExists(library.cover)) ? library.cover : data.header_image;
  if (cover) plan.push({ label: 'cover', url: cover, stem: 'cover' });
  const background = (await urlExists(library.background))
    ? library.background
    : (data.background_raw ?? data.screenshots?.[0]?.path_full);
  if (background) plan.push({ label: 'background', url: background, stem: 'background' });
  if (await urlExists(library.logo)) plan.push({ label: 'logo', url: library.logo, stem: 'logo' });
  const shots = (data.screenshots ?? []).map((s) => s.path_full).filter(Boolean);
  shots.slice(0, screenshotCount).forEach((url, i) => {
    plan.push({ label: `screenshot ${i + 1}`, url, stem: `screenshots/${i + 1}` });
  });
  return plan;
}

export async function runSteam(argv: string[]): Promise<number> {
  const { values, positionals } = parseArgs({
    args: argv,
    options: {
      out: { type: 'string' },
      yes: { type: 'boolean', default: false },
      help: { type: 'boolean', short: 'h' },
    },
    allowPositionals: true,
  });
  if (values.help) {
    info(STEAM_USAGE);
    return 0;
  }
  if (positionals.length > 1) usage(STEAM_USAGE);
  acceptDefaults(values.yes);
  const outDir = resolveOutDir(values.out);

  const rawId = positionals[0] ?? (await askRequired('Steam app id or store URL'));
  const appId = parseAppId(rawId);
  if (appId === undefined) fail(`could not read a numeric Steam app id from "${rawId}"`);

  info(`Fetching metadata for app ${appId}…`);
  const data = await fetchAppDetails(appId);
  info(`\nFound: ${data.name}\n`);

  const title = await askRequired('title', data.name);
  const id = await askGameId(outDir, slugifyTitle(title));
  const developer = await askRequired('developer', (data.developers ?? []).join(', ') || 'Unknown');
  const publisher = await ask(
    'publisher (blank to omit)',
    (data.publishers ?? []).join(', ') || developer,
  );
  const releaseDate = await askRequired(
    'releaseDate (year, or e.g. TBA)',
    releaseYear(data.release_date?.date),
  );
  const players = await askRequired('players', inferPlayers(data.categories));
  const country = await askCountries('country (ISO codes, comma-separated; blank to omit)');
  const tags = await askList('tags (comma-separated)', inferTags(data));
  const screenshotCount = await askScreenshotCount((data.screenshots ?? []).length);
  const qrUrl = await askRequired('qrUrl', `https://store.steampowered.com/app/${appId}/`);
  const qrLabel = await ask('qrLabel', 'Get it on Steam');
  const description = splitParagraphs(data.about_the_game ?? data.short_description ?? '');

  const dir = path.join(outDir, id);
  fs.mkdirSync(path.join(dir, 'screenshots'), { recursive: true });
  await downloadAll(await planDownloads(appId, data, screenshotCount), dir);

  return finishScaffold(
    dir,
    id,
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
      description,
      launchers: [{ label: 'Play', type: 'steam', appId }],
    },
    [
      'Review the cover (shown as a square tile) and the description (split from the store',
      'blurb heuristically).',
    ],
  );
}
