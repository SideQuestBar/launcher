// SPDX-License-Identifier: GPL-3.0-or-later
import fs from 'node:fs';
import path from 'node:path';
import { parseArgs } from 'node:util';
import { downloadAll } from '../lib/download';
import {
  desktopPlatforms,
  fetchItchGame,
  inferItchPlayers,
  inferItchReleaseYear,
  parseItchUrl,
  planItchDownloads,
} from '../lib/itch';
import { acceptDefaults, ask, askList, askRequired } from '../lib/prompt';
import { slugifyTitle, splitParagraphs } from '../lib/steam';
import { fail, info, usage, warn } from '../lib/ui';
import { askCountries, askGameId, askLauncher } from './new';
import { askScreenshotCount, finishScaffold, resolveOutDir } from './scaffold';

export const ITCH_USAGE = `Usage: side-launcher-cli itch [page-url] [options]

Scaffolds a package from an itch.io game page (https://<studio>.itch.io/<game>):
manifest.yaml with the title, authors, genre, tags, player count and
description, plus the cover and screenshots. itch.io does not host game
builds for download by tools, so the launch option is asked for like in
\`new\` - download the build from the page into the package afterwards.

  --out <dir>          parent folder for the package (default: ./games next
                       to a ./config.yaml, else the current directory)
  --yes                accept every default without asking`;

export async function runItch(argv: string[]): Promise<number> {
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
    info(ITCH_USAGE);
    return 0;
  }
  if (positionals.length > 1) usage(ITCH_USAGE);
  acceptDefaults(values.yes);
  const outDir = resolveOutDir(values.out);

  const rawUrl = positionals[0] ?? (await askRequired('itch.io game page URL'));
  const page = parseItchUrl(rawUrl);
  if (!page)
    fail(`"${rawUrl}" is not an itch.io game page (expected https://<studio>.itch.io/<game>)`);

  info(`Fetching ${page.url}…`);
  const game = await fetchItchGame(page);
  info(`\nFound: ${game.title}${game.authors.length > 0 ? ` by ${game.authors.join(', ')}` : ''}`);
  const platforms = game.panel.Platforms ?? [];
  if (platforms.length > 0) info(`Platforms: ${platforms.join(', ')}`);
  if (game.panel.Inputs) info(`Inputs: ${game.panel.Inputs.join(', ')}`);
  if (game.uploads.length > 0) {
    info('Downloads on the page:');
    for (const u of game.uploads) info(`  - ${u.name}${u.size ? ` (${u.size})` : ''}`);
  }
  if (platforms.length > 0 && desktopPlatforms(game.panel).length === 0)
    warn(
      'warning: no Windows, Linux or macOS build is listed - the launcher cannot run browser or mobile games',
    );
  info('');

  const title = await askRequired('title', game.title);
  const id = await askGameId(outDir, slugifyTitle(title));
  const developer = await askRequired('developer', game.authors.join(', ') || 'Unknown');
  const publisher = await ask('publisher (blank to omit)', developer);
  const releaseDate = await askRequired(
    'releaseDate (year, or e.g. TBA)',
    inferItchReleaseYear(game.panel) ?? String(new Date().getFullYear()),
  );
  const players = await askRequired('players', inferItchPlayers(game.panel));
  const country = await askCountries('country (ISO codes, comma-separated; blank to omit)');
  const tags = await askList('tags (comma-separated)', game.tags);
  const screenshotCount = await askScreenshotCount(game.screenshots.length);
  const qrUrl = await askRequired('qrUrl', page.url);
  const qrLabel = await ask('qrLabel', 'Get it on itch.io');
  const launcher = await askLauncher(id);
  const description = splitParagraphs(game.descriptionHtml);

  const dir = path.join(outDir, id);
  fs.mkdirSync(path.join(dir, 'screenshots'), { recursive: true });
  const { plan, notes } = planItchDownloads(game, screenshotCount);
  await downloadAll(plan, dir);

  notes.push(
    `Next, download the game build from ${page.url}`,
    `into ${dir}`,
    'and point the launch option at it. Review the cover (shown as a square tile) and the',
    'description (cut from the page text heuristically).',
  );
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
      launchers: [launcher],
    },
    notes,
  );
}
