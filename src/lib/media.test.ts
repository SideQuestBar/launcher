// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-01 - classifyMedia. Trivial today (always image), kept so the
// wrapper has test coverage when future video kinds are added.

import { describe, expect, it } from 'vitest';
import { classifyMedia } from './media';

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
