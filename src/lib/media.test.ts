// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-01 - classifyMedia. Trivial today (always image), kept so the
// wrapper has test coverage when future video kinds are added.

import { describe, expect, it } from 'vitest';
import { DEFAULT_UI_CONFIG, type Game } from '../types';
import {
  classifyMedia,
  resolveAssetUrl,
  resolveGameAssetUrls,
  resolveUiConfigAssetUrls,
  TILE_THUMBNAIL_PX,
  tileImageUrl,
} from './media';

describe('classifyMedia', () => {
  it('returns image kind for any URL', () => {
    expect(classifyMedia('game-asset://games/x/screenshot1.jpg')).toEqual({
      kind: 'image',
      url: 'game-asset://games/x/screenshot1.jpg',
    });
  });

  it('preserves the URL byte-for-byte', () => {
    const url = 'https://example.com/path/with%20spaces?q=1';
    expect(classifyMedia(url).url).toBe(url);
  });

  it('classifies the empty string as image (no special-case)', () => {
    expect(classifyMedia('').kind).toBe('image');
  });
});

// Dev builds route asset schemes through the Vite dev server because
// WebKitGTK 2.54+ blocks custom-scheme images on the http:// dev page.
describe('resolveAssetUrl', () => {
  it('leaves every URL untouched in production builds', () => {
    expect(resolveAssetUrl('game-asset://games/celeste/cover.jpg', false)).toBe(
      'game-asset://games/celeste/cover.jpg',
    );
    expect(resolveAssetUrl('app-asset://logo.png', false)).toBe('app-asset://logo.png');
  });

  it('maps game-asset:// under games/, dropping the authority placeholder', () => {
    expect(resolveAssetUrl('game-asset://games/celeste/cover.jpg', true)).toBe(
      '/__app-data/games/celeste/cover.jpg',
    );
    expect(resolveAssetUrl('GAME-ASSET://whatever/celeste/s1.jpg', true)).toBe(
      '/__app-data/games/celeste/s1.jpg',
    );
  });

  it('maps app-asset:// keeping authority and path', () => {
    expect(resolveAssetUrl('app-asset://logo.png', true)).toBe('/__app-data/logo.png');
    expect(resolveAssetUrl('app-asset://branding/notch.svg', true)).toBe(
      '/__app-data/branding/notch.svg',
    );
  });

  it('preserves percent-encoding for the dev server to decode', () => {
    expect(resolveAssetUrl('game-asset://games/my%20game/cover.jpg', true)).toBe(
      '/__app-data/games/my%20game/cover.jpg',
    );
  });

  it('passes other schemes through in dev', () => {
    expect(resolveAssetUrl('https://example.com/a.png', true)).toBe('https://example.com/a.png');
    expect(resolveAssetUrl('/local.png', true)).toBe('/local.png');
  });
});

describe('resolveGameAssetUrls', () => {
  const game: Game = {
    id: 'celeste',
    title: 'Celeste',
    developer: 'EXOK',
    players: '1',
    country: ['CA'],
    releaseDate: '2018',
    coverUrl: 'game-asset://games/celeste/cover.jpg',
    backgroundUrl: 'https://example.com/bg.jpg',
    screenshotUrls: ['game-asset://games/celeste/s1.jpg', 'game-asset://games/celeste/s2.jpg'],
    qrUrl: 'https://example.com/store',
    launchOptions: [
      {
        label: null,
        description: null,
        imageUrl: null,
        personalSave: false,
        type: 'steam',
        appId: 504230,
      },
    ],
    controllerLayout: {},
    description: [],
  };

  it('rewrites every image field in dev and leaves qrUrl (QR payload) alone', () => {
    const out = resolveGameAssetUrls(game, true);
    expect(out.coverUrl).toBe('/__app-data/games/celeste/cover.jpg');
    expect(out.logoUrl).toBeUndefined();
    expect(out.backgroundUrl).toBe('https://example.com/bg.jpg');
    expect(out.screenshotUrls).toEqual([
      '/__app-data/games/celeste/s1.jpg',
      '/__app-data/games/celeste/s2.jpg',
    ]);
    expect(out.qrUrl).toBe('https://example.com/store');
    expect(game.coverUrl).toBe('game-asset://games/celeste/cover.jpg');
  });

  it('returns the same object in production builds', () => {
    expect(resolveGameAssetUrls(game, false)).toBe(game);
  });

  it('rewrites launch-option images and keeps missing ones null', () => {
    const multi: Game = {
      ...game,
      launchOptions: [
        { ...game.launchOptions[0], imageUrl: 'game-asset://games/celeste/launch/1.jpg' },
        { ...game.launchOptions[0], imageUrl: null },
      ],
    };
    const out = resolveGameAssetUrls(multi, true);
    expect(out.launchOptions.map((o) => o.imageUrl)).toEqual([
      '/__app-data/games/celeste/launch/1.jpg',
      null,
    ]);
    // The launcher fields ride along untouched.
    expect(out.launchOptions[0].type).toBe('steam');
  });
});

describe('resolveUiConfigAssetUrls', () => {
  it('rewrites the notch image in dev', () => {
    const cfg = { ...DEFAULT_UI_CONFIG, notch: { image: 'app-asset://logo.png', text: 'Hi' } };
    expect(resolveUiConfigAssetUrls(cfg, true).notch).toEqual({
      image: '/__app-data/logo.png',
      text: 'Hi',
    });
  });

  it('returns the same object without a notch image or in production', () => {
    const cfg = { ...DEFAULT_UI_CONFIG, notch: { image: 'app-asset://logo.png' } };
    expect(resolveUiConfigAssetUrls(cfg, false)).toBe(cfg);
    expect(resolveUiConfigAssetUrls(DEFAULT_UI_CONFIG, true)).toBe(DEFAULT_UI_CONFIG);
  });
});

describe('tileImageUrl', () => {
  it('asks the game-asset handler for a tile-sized copy', () => {
    expect(tileImageUrl('game-asset://games/celeste/cover.jpg')).toBe(
      `game-asset://games/celeste/cover.jpg?thumb=${TILE_THUMBNAIL_PX}`,
    );
    expect(tileImageUrl('GAME-ASSET://games/celeste/launch/1.png?v=2')).toBe(
      `GAME-ASSET://games/celeste/launch/1.png?v=2&thumb=${TILE_THUMBNAIL_PX}`,
    );
  });

  it('leaves every other URL alone: nothing else can scale it', () => {
    for (const url of [
      '/__app-data/games/celeste/cover.jpg',
      'https://example.com/cover.jpg',
      'app-asset://logo.png',
      '/default-cover.png',
    ]) {
      expect(tileImageUrl(url)).toBe(url);
    }
  });
});
