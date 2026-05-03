// SPDX-License-Identifier: GPL-3.0-or-later
// packageImagePath - the help.md image rule shared by the renderer and the
// side-launcher-cli validator.

import { describe, expect, it } from 'vitest';
import { packageImagePath } from './packagePath';

describe('packageImagePath', () => {
  it('accepts images at the package root and in subfolders', () => {
    expect(packageImagePath('myimage.gif')).toEqual(['myimage.gif']);
    expect(packageImagePath('help/myimage.png')).toEqual(['help', 'myimage.png']);
    expect(packageImagePath('./help/diagram.SVG')).toEqual(['help', 'diagram.SVG']);
    expect(packageImagePath(' shot.jpeg ')).toEqual(['shot.jpeg']);
    expect(packageImagePath('help/anim.webp')).toEqual(['help', 'anim.webp']);
  });

  it('decodes percent-encoded names', () => {
    expect(packageImagePath('help/my%20map.jpg')).toEqual(['help', 'my map.jpg']);
  });

  it.each([
    '',
    '/etc/passwd.png',
    '//evil.example/x.png',
    '../other-game/cover.png',
    'help/../../other-game/cover.png',
    '%2e%2e/other-game/cover.png',
    'help%2F..%2F..%2Fx.png',
    '..%5Cx.png',
    'help\\..\\x.png',
    'a%00.png',
    '%zz.png',
    'https://example.com/a.png',
    'game-asset://games/other/cover.png',
    'app-asset://logo.png',
    'data:image/png;base64,AAAA',
    'C:/x.png',
    'map.png?v=2',
    'map.png#top',
  ])('refuses %j', (ref) => {
    expect(packageImagePath(ref)).toBeNull();
  });

  it.each([
    'notes.txt',
    'manifest.yaml',
    'map.avif',
    'png',
    'help/',
  ])('refuses non-image file %j', (ref) => {
    expect(packageImagePath(ref)).toBeNull();
  });
});
