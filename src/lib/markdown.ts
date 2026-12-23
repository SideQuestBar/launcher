// SPDX-License-Identifier: GPL-3.0-or-later
import { marked } from 'marked';
import { logError } from './log';
import { resolveAssetUrl } from './media';
import { packageImagePath } from './packagePath';

const DANGEROUS_TAGS = new Set([
  'script',
  'style',
  'iframe',
  'object',
  'embed',
  'link',
  'meta',
  'base',
  'form',
  'input',
  'button',
  'textarea',
  // svg/math can host <script> children that the walker would otherwise need
  // to descend into. We don't need either for help/license/about content, so
  // refusing the whole subtree is simpler than auditing every nested node.
  'svg',
  'math',
  // <template> content lives in a detached DocumentFragment that
  // `createTreeWalker` never descends into, yet `innerHTML` serialises it
  // back out verbatim - so anything inside would bypass sanitisation
  // entirely. Dropping the element removes the whole subtree with it.
  'template',
  // Their content is plain text to one parse and markup to the next one: the
  // sanitiser parses without scripting, where `<noscript><!--</noscript>…` is
  // a comment, and the page then parses the result with scripting.
  'noscript',
  'noembed',
  'noframes',
  'xmp',
  'plaintext',
  // <marquee> isn't dangerous on its own but is the textbook "this should
  // never have shipped" element - strip it to keep the surface tight.
  'marquee',
]);

// Attributes that can execute script, navigate, or smuggle markup even on
// otherwise-safe elements. `style` is here because CSS `expression(...)`,
// `behavior:`, and `background:url(javascript:…)` are all viable XSS paths
// under permissive renderers; we choose to forbid inline style entirely.
// `id` / `name` are dropped as well: they publish the element as a named
// property on `window` / `document` (DOM clobbering), which lets rendered
// markdown shadow a global the app later reads. `srcset`, `poster` and
// `background` load images from URLs the `src` checks below never see, which
// would let a game's help page sidestep its package-only image rule.
const DANGEROUS_ATTRS = new Set([
  'style',
  'formaction',
  'srcdoc',
  'xlink:href',
  'id',
  'name',
  'srcset',
  'poster',
  'background',
]);

// The trailing `\/(?![\/\\])` alternative accepts same-origin absolute paths
// (`/help/img.png`) but not scheme-relative URLs: `//evil.example` - and
// `/\evil.example`, which special-scheme URL parsing normalises to the same
// thing - would navigate the kiosk webview off-app.
const SAFE_URI_SCHEMES = /^(?:https?:|mailto:|game-asset:|app-asset:|tel:|#|\/(?![/\\]))/i;

/**
 * Strip elements and attributes that could execute script or break the
 * kiosk shell. Help/license/game-description markdown is loaded from the
 * local config directory - not network-supplied - so the threat model is
 * "operator pastes a stray <script> tag", not full untrusted input. We
 * therefore default-deny dangerous tags and scrub `on*` handlers and
 * non-safe-scheme URIs, but leave the rest of the parsed markup intact.
 *
 * `root` is the parsed template's `.content` DocumentFragment in
 * production; tests may pass a real element. We start iteration from
 * `walker.nextNode()` rather than `root` directly because
 * `DocumentFragment.tagName` is undefined (it inherits from `Node`, not
 * `Element`) - and we only want to inspect actual Elements anyway.
 */
function sanitizeNode(root: HTMLElement | DocumentFragment, gameId?: string): void {
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_ELEMENT | NodeFilter.SHOW_COMMENT);
  const toRemove: (Element | Comment)[] = [];
  let current = walker.nextNode() as Element | Comment | null;
  while (current) {
    if (current instanceof Comment || DANGEROUS_TAGS.has(current.tagName.toLowerCase())) {
      toRemove.push(current);
    } else {
      for (const attr of Array.from(current.attributes)) {
        const name = attr.name.toLowerCase();
        if (name.startsWith('on') || DANGEROUS_ATTRS.has(name)) {
          current.removeAttribute(attr.name);
          continue;
        }
        if (name === 'src' && gameId !== undefined) {
          const segments = packageImagePath(attr.value);
          if (segments)
            current.setAttribute('src', resolveAssetUrl(gameAssetUrl(gameId, segments)));
          else current.removeAttribute(attr.name);
          continue;
        }
        if (name === 'href' || name === 'src') {
          // Strip *all* whitespace (including tabs and newlines, which a
          // bare `.trim()` would leave intact inside the URL) before
          // scheme-matching. `<a href="\t\njavascript:…">` is otherwise
          // accepted by HTML parsers but bypasses the allowlist.
          const collapsed = attr.value.replace(/\s+/g, '');
          if (!SAFE_URI_SCHEMES.test(collapsed)) {
            current.removeAttribute(attr.name);
          } else if (name === 'src') {
            const resolved = resolveAssetUrl(collapsed);
            if (resolved !== collapsed) current.setAttribute('src', resolved);
          }
        }
      }
    }
    current = walker.nextNode() as Element | Comment | null;
  }
  for (const el of toRemove) el.remove();
}

function gameAssetUrl(gameId: string, segments: string[]): string {
  const path = segments.map(encodeURIComponent).join('/');
  return `game-asset://games/${encodeURIComponent(gameId)}/${path}`;
}

export interface RenderMarkdownOptions {
  /**
   * Set when rendering a game's own help.md. Images may then only come from
   * that game's package folder, referenced relative to it (`map.png`,
   * `help/map.png`; see `packageImagePath`), and are rewritten to the
   * package's `game-asset://` URL. Every other image source is dropped.
   */
  gameId?: string;
}

export function renderMarkdown(input: string, options: RenderMarkdownOptions = {}): string {
  try {
    const raw = marked.parse(input, { async: false }) as string;
    const tpl = document.createElement('template');
    tpl.innerHTML = raw;
    sanitizeNode(tpl.content, options.gameId);
    return tpl.innerHTML;
  } catch (err) {
    // Thousands of nested quotes overflow the parser's stack. Callers render
    // while a game starts, so they get the plain text instead of an exception.
    logError('Cannot render Markdown', err);
    return input
      .split(/\n\s*\n/)
      .map((text) => {
        const p = document.createElement('p');
        p.textContent = text;
        return p.outerHTML;
      })
      .join('\n');
  }
}
