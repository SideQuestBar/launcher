// SPDX-License-Identifier: GPL-3.0-or-later
// Package-relative image references in a game's help.md (`map.png`,
// `help/map.png`). Pure and DOM-free: the side-launcher-cli validator
// imports it too, so `check` and the renderer agree on what is allowed.

/** Image types help.md may embed. */
export const HELP_IMAGE_EXTENSIONS = ['svg', 'jpg', 'jpeg', 'png', 'gif', 'webp'] as const;

/**
 * Validates an image reference from a game's help.md and returns its
 * decoded path segments inside the package, or `null` when it may not be
 * shown: URLs and anything else with a scheme, absolute paths, `..`
 * segments (also when percent-encoded), and non-image file types.
 */
export function packageImagePath(raw: string): string[] | null {
  const ref = raw.trim();
  // `:` catches every scheme (https:, game-asset:, data:, …); `?` / `#`
  // have no meaning for a file on disk.
  if (!ref || /[:?#\\]/.test(ref) || ref.startsWith('/')) return null;
  let decoded: string;
  try {
    decoded = decodeURIComponent(ref);
  } catch {
    return null;
  }
  // Checked again after decoding: `%2F` and `%5C` become separators, `%00`
  // a NUL byte.
  // biome-ignore lint/suspicious/noControlCharactersInRegex: rejecting control characters is the point
  if (/[\u0000-\u001f\\]/.test(decoded) || decoded.startsWith('/')) return null;
  const segments = decoded.split('/').filter((s) => s !== '' && s !== '.');
  if (segments.length === 0 || segments.includes('..')) return null;
  const file = segments[segments.length - 1];
  const ext = file.slice(file.lastIndexOf('.') + 1).toLowerCase();
  if (!file.includes('.') || !(HELP_IMAGE_EXTENSIONS as readonly string[]).includes(ext)) {
    return null;
  }
  return segments;
}
