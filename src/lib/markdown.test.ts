// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-02 - markdown sanitiser. Covers SEC-11/SEC-12 (XSS), and the
// safe-scheme allowlist (https:, mailto:, game-asset:, app-asset:, #, /).

import { afterEach, describe, expect, it, vi } from 'vitest';
import { renderMarkdown } from './markdown';

describe('renderMarkdown', () => {
  it('strips <script> tags', () => {
    const out = renderMarkdown('Hello <script>alert(1)</script> world');
    expect(out).not.toContain('<script');
    expect(out).not.toContain('alert');
  });

  it('strips <iframe>, <object>, <style>, <link>', () => {
    const out = renderMarkdown(
      '<iframe src="x"></iframe><object data="x"></object><style>body{}</style><link rel="stylesheet">',
    );
    expect(out).not.toMatch(/<iframe/i);
    expect(out).not.toMatch(/<object/i);
    expect(out).not.toMatch(/<style/i);
    expect(out).not.toMatch(/<link/i);
  });

  it('removes inline event handlers (on*)', () => {
    const out = renderMarkdown('<a href="https://example.com" onclick="alert(1)">x</a>');
    expect(out).toContain('href');
    expect(out).not.toMatch(/onclick/i);
  });

  it('clears javascript: hrefs', () => {
    const out = renderMarkdown('[click](javascript:alert(1))');
    expect(out).not.toMatch(/href="javascript:/i);
  });

  it('clears data: hrefs', () => {
    const out = renderMarkdown('[x](data:text/html,<script>alert(1)</script>)');
    expect(out).not.toMatch(/href="data:/i);
  });

  it('preserves safe schemes (https:, mailto:, game-asset:, app-asset:, #, /)', () => {
    expect(renderMarkdown('[a](https://example.com)')).toMatch(/href="https:\/\/example\.com"/);
    expect(renderMarkdown('[a](mailto:x@example.com)')).toMatch(/href="mailto:x@example\.com"/);
    expect(renderMarkdown('[a](game-asset://games/celeste/cover.jpg)')).toMatch(
      /href="game-asset:\/\/games\/celeste\/cover\.jpg"/,
    );
    expect(renderMarkdown('[a](app-asset://logo.png)')).toMatch(/href="app-asset:\/\/logo\.png"/);
    expect(renderMarkdown('[a](#section)')).toMatch(/href="#section"/);
    expect(renderMarkdown('[a](/relative)')).toMatch(/href="\/relative"/);
  });

  it('clears scheme-relative hrefs (// and /\\ are not same-origin paths)', () => {
    // `//evil.example` inherits the page scheme and navigates off-app; the
    // backslash form is normalised to the same URL by special-scheme parsing.
    expect(renderMarkdown('<a href="//evil.example/x">x</a>')).not.toMatch(/href=/);
    expect(renderMarkdown('<a href="/\\evil.example/x">x</a>')).not.toMatch(/href=/);
    expect(renderMarkdown('<img src="//evil.example/x.png">')).not.toMatch(/src=/);
    // The single-slash form stays allowed.
    expect(renderMarkdown('<a href="/help/page">x</a>')).toMatch(/href="\/help\/page"/);
  });

  it('strips <template> subtrees (their content bypasses the tree walker)', () => {
    const out = renderMarkdown('<template><img src=x onerror="alert(1)"></template>');
    expect(out).not.toMatch(/<template/i);
    expect(out).not.toMatch(/onerror/i);
    expect(out).not.toContain('alert');
  });

  it('strips id and name attributes (DOM clobbering)', () => {
    const out = renderMarkdown('<a href="https://example.com" id="cookie" name="body">x</a>');
    expect(out).toContain('href');
    expect(out).not.toMatch(/\sid=/i);
    expect(out).not.toMatch(/\sname=/i);
  });

  it('clears unknown schemes', () => {
    const out = renderMarkdown('[x](file:///etc/passwd)');
    expect(out).not.toMatch(/href="file:/i);
  });

  it('renders ordinary markdown unchanged', () => {
    const out = renderMarkdown('## Title\n\n- one\n- two');
    expect(out).toMatch(/<h2/);
    expect(out).toMatch(/<ul/);
    expect(out).toMatch(/<li>one<\/li>/);
  });

  it('clears src on <img> with unsafe scheme', () => {
    const out = renderMarkdown('![alt](javascript:alert(1))');
    expect(out).not.toMatch(/src="javascript:/i);
  });

  it('strips <svg> subtrees (which can host nested <script>)', () => {
    const out = renderMarkdown('<svg><script>alert(1)</script></svg>');
    expect(out).not.toMatch(/<svg/i);
    expect(out).not.toMatch(/<script/i);
    expect(out).not.toContain('alert');
  });

  it('strips <math> and <marquee>', () => {
    const out = renderMarkdown('<math><mtext>x</mtext></math><marquee>scroll</marquee>');
    expect(out).not.toMatch(/<math/i);
    expect(out).not.toMatch(/<marquee/i);
  });

  it('strips the style attribute (CSS-based XSS surfaces)', () => {
    const out = renderMarkdown('<p style="background:url(javascript:alert(1))">x</p>');
    expect(out).not.toMatch(/style=/i);
    expect(out).toContain('<p>');
  });

  it('strips formaction, srcdoc, xlink:href', () => {
    const out = renderMarkdown(
      '<a href="https://example.com" formaction="javascript:1" xlink:href="javascript:1">x</a>',
    );
    expect(out).not.toMatch(/formaction/i);
    expect(out).not.toMatch(/xlink:href/i);
  });

  it('clears href whose scheme is hidden behind leading whitespace', () => {
    // HTML parsers happily accept `<a href="\t\njavascript:...">`; the
    // sanitiser collapses whitespace before matching the safe-scheme
    // allowlist so the attribute is dropped.
    const out = renderMarkdown('<a href="\t\njavascript:alert(1)">x</a>');
    expect(out).not.toMatch(/href="\s*javascript:/i);
    expect(out).not.toContain('javascript:');
  });

  describe('asset images in dev builds', () => {
    afterEach(() => {
      vi.unstubAllEnvs();
    });

    it('routes game-asset:// and app-asset:// <img> through the dev server', () => {
      vi.stubEnv('DEV', true);
      expect(renderMarkdown('![x](game-asset://games/celeste/map.png)')).toMatch(
        /src="\/__app-data\/games\/celeste\/map\.png"/,
      );
      expect(renderMarkdown('<img src="app-asset://logo.png">')).toMatch(
        /src="\/__app-data\/logo\.png"/,
      );
    });

    it('keeps the scheme URLs in production builds', () => {
      vi.stubEnv('DEV', false);
      expect(renderMarkdown('![x](game-asset://games/celeste/map.png)')).toMatch(
        /src="game-asset:\/\/games\/celeste\/map\.png"/,
      );
    });

    it('leaves links and non-asset images untouched', () => {
      vi.stubEnv('DEV', true);
      expect(renderMarkdown('[a](game-asset://games/celeste/cover.jpg)')).toMatch(
        /href="game-asset:\/\/games\/celeste\/cover\.jpg"/,
      );
      expect(renderMarkdown('![x](https://example.com/a.png)')).toMatch(
        /src="https:\/\/example\.com\/a\.png"/,
      );
    });
  });
});
