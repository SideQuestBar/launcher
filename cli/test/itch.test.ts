// SPDX-License-Identifier: GPL-3.0-or-later
// itch.io page parsing against a trimmed copy of a real game page's markup.

import { describe, expect, it } from 'bun:test';
import {
  desktopPlatforms,
  extractCover,
  extractDescription,
  extractScreenshots,
  extractUploads,
  inferItchPlayers,
  inferItchReleaseYear,
  inferItchTags,
  isGifUrl,
  parseInfoPanel,
  parseItchUrl,
  planItchDownloads,
} from '../src/lib/itch';
import { splitParagraphs } from '../src/lib/steam';

const PAGE = `<!DOCTYPE HTML><html><head>
<meta property="og:image" content="https://img.itch.zone/aW1n/original/cover.png"/>
<meta content="Climb a mountain" property="og:description"/>
</head><body>
<h1 itemprop="name" class="game_title">The Choicer Voicer</h1>
<div class="formatted_description user_formatted"><p>
\t<strong>THE CHOICER VOICER</strong><br>
\t<em>a party game about voices</em>
</p><div class="nested"><p>Pick a voice &amp; shout. It&#x27;s silly.</p></div>
<p>Made in Godot.</p></div><div class="more_information_toggle">
<div id="game_info_panel_1" class="game_info_panel_widget base_widget"><table><tbody>
<tr><td>Status</td><td><a href="https://itch.io/games/released">Released</a></td></tr>
<tr><td>Platforms</td><td><a href="https://itch.io/games/html5">HTML5</a>, <a href="https://itch.io/games/platform-windows">Windows</a>, <a href="https://itch.io/games/platform-linux">Linux</a></td></tr>
<tr><td>Release date</td><td><abbr title="04 February 2020 @ 21:00 UTC">Feb 04, 2020</abbr></td></tr>
<tr><td>Rating</td><td><div class="aggregate_rating">Rated 4.8 out of 5 stars</div></td></tr>
<tr><td>Author</td><td><a href="https://yeahmaybe.itch.io">YeahMaybe</a></td></tr>
<tr><td>Genre</td><td><a href="https://itch.io/games/genre-platformer">Platformer</a></td></tr>
<tr><td>Made with</td><td><a href="https://itch.io/games/made-with-renpy">Ren&#039;Py</a></td></tr>
<tr><td>Tags</td><td><a href="https://itch.io/games/tag-2d">2D</a>, <a href="https://itch.io/games/tag-platformer">platformer</a>, <a href="https://itch.io/games/tag-party-game">party-game</a></td></tr>
<tr><td>Inputs</td><td><a href="https://itch.io/games/input-gamepad">Gamepad (any)</a></td></tr>
<tr><td>Multiplayer</td><td><a href="https://itch.io/games/multiplayer-local">Local multiplayer</a></td></tr>
<tr><td>Player count</td><td>1 - 4</td></tr>
</tbody></table></div></div>
<div class="upload"><div class="upload_name"><strong title="choicer-win.zip" class="name">choicer-win.zip</strong> <span class="file_size"><span>96 MB</span></span></div></div>
<div class="upload"><div class="upload_name"><strong class="name">choicer-linux.zip</strong></div></div>
<div class="screenshot_list"><a target="_blank" data-image_lightbox="true" href="https://img.itch.zone/a/original/1.gif"><img src="https://img.itch.zone/a/347x500/1.gif"/></a><a href="https://img.itch.zone/b/original/2.png" target="_blank"><img src="x"/></a><a href="https://img.itch.zone/c/original/3.jpg"><img src="y"/></a></div>
<div class="footer"><a href="https://itch.io/">itch.io</a></div>
</body></html>`;

describe('itch.io page URLs', () => {
  it('accepts studio.itch.io/game in its common spellings', () => {
    const expected = {
      user: 'yeahmaybe',
      slug: 'the-choicer-voicer',
      url: 'https://yeahmaybe.itch.io/the-choicer-voicer',
    };
    expect(parseItchUrl('https://yeahmaybe.itch.io/the-choicer-voicer')).toEqual(expected);
    expect(parseItchUrl(' YeahMaybe.itch.io/the-choicer-voicer/comments?x=1 ')).toEqual(expected);
    expect(parseItchUrl('http://yeahmaybe.itch.io/the-choicer-voicer#more')).toEqual(expected);
  });

  it('rejects anything that is not a game page', () => {
    expect(parseItchUrl('https://itch.io/games/local-multiplayer')).toBeUndefined();
    expect(parseItchUrl('https://www.itch.io/foo')).toBeUndefined();
    expect(parseItchUrl('https://store.steampowered.com/app/504230')).toBeUndefined();
    expect(parseItchUrl('not a url')).toBeUndefined();
  });
});

describe('itch.io page parsing', () => {
  const panel = parseInfoPanel(PAGE);

  it('reads the information panel, skipping the rating widget', () => {
    expect(panel.Platforms).toEqual(['HTML5', 'Windows', 'Linux']);
    expect(panel['Made with']).toEqual(["Ren'Py"]);
    expect(panel['Player count']).toEqual(['1 - 4']);
    expect(panel['Release date']).toEqual(['04 February 2020 @ 21:00 UTC']);
    expect(panel.Rating).toBeUndefined();
    expect(parseInfoPanel('<html></html>')).toEqual({});
  });

  it('derives manifest defaults from the panel', () => {
    expect(inferItchReleaseYear(panel)).toBe('2020');
    expect(inferItchReleaseYear({ Published: ['12 March 2024 @ 10:00 UTC'] })).toBe('2024');
    expect(inferItchReleaseYear({})).toBeUndefined();
    expect(inferItchPlayers(panel)).toBe('1-4');
    expect(inferItchPlayers({ Multiplayer: ['Local multiplayer'] })).toBe('1-4');
    expect(inferItchPlayers({ Multiplayer: ['Server-based networked multiplayer'] })).toBe('1+');
    expect(inferItchPlayers({})).toBe('1');
    expect(inferItchTags(panel, ['ignored'])).toEqual(['Platformer', '2D', 'party-game']);
    expect(inferItchTags({}, ['dark-humor', 'pixel-art'])).toEqual(['Dark Humor', 'Pixel Art']);
    expect(desktopPlatforms(panel)).toEqual(['Windows', 'Linux']);
    expect(desktopPlatforms({ Platforms: ['HTML5', 'Android'] })).toEqual([]);
  });

  it('extracts the description with nested blocks intact', () => {
    const html = extractDescription(PAGE);
    expect(html).toContain('Made in Godot.');
    expect(html).not.toContain('more_information_toggle');
    expect(splitParagraphs(html)).toEqual([
      'THE CHOICER VOICER a party game about voices',
      "Pick a voice & shout. It's silly.",
      'Made in Godot.',
    ]);
    expect(extractDescription('<html></html>')).toBe('');
  });

  it('finds the cover, the full-size screenshots and the downloads', () => {
    expect(extractCover(PAGE)).toBe('https://img.itch.zone/aW1n/original/cover.png');
    expect(extractScreenshots(PAGE)).toEqual([
      'https://img.itch.zone/a/original/1.gif',
      'https://img.itch.zone/b/original/2.png',
      'https://img.itch.zone/c/original/3.jpg',
    ]);
    expect(extractUploads(PAGE)).toEqual([
      { name: 'choicer-win.zip', size: '96 MB' },
      { name: 'choicer-linux.zip', size: undefined },
    ]);
    expect(isGifUrl('https://img.itch.zone/a/original/1.gif')).toBe(true);
    expect(isGifUrl('https://img.itch.zone/a/original/1.png?x=.gif')).toBe(false);
  });
});

describe('planItchDownloads', () => {
  const base = {
    page: { user: 'u', slug: 's', url: 'https://u.itch.io/s' },
    title: 't',
    authors: [],
    tags: [],
    descriptionHtml: '',
    panel: {},
    uploads: [],
    cover: 'https://x/cover.png',
    screenshots: ['https://x/1.gif', 'https://x/2.png', 'https://x/3.png'],
  };

  it('skips GIFs and uses the first still screenshot as background', () => {
    const { plan, notes } = planItchDownloads(base, 6);
    expect(plan.map((d) => [d.stem, d.url])).toEqual([
      ['cover', 'https://x/cover.png'],
      ['background', 'https://x/2.png'],
      ['screenshots/1', 'https://x/2.png'],
      ['screenshots/2', 'https://x/3.png'],
    ]);
    expect(notes).toEqual([
      '1 animated GIF screenshot was skipped - the launcher needs JPEG, PNG or WebP.',
    ]);
  });

  it('falls back to a screenshot when the cover is an animated GIF', () => {
    const { plan, notes } = planItchDownloads({ ...base, cover: 'https://x/cover.gif' }, 0);
    expect(plan.map((d) => d.stem)).toEqual(['cover', 'background']);
    expect(plan[0].url).toBe('https://x/2.png');
    expect(notes[0]).toContain('animated GIF');
    expect(notes[0]).toContain('replace cover.*');
  });

  it('says so when nothing usable is there', () => {
    const { plan, notes } = planItchDownloads({ ...base, cover: undefined, screenshots: [] }, 6);
    expect(plan).toEqual([]);
    expect(notes).toEqual(['No usable cover or screenshot found - add cover.jpg by hand.']);
  });
});
