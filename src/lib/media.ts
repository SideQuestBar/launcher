// SPDX-License-Identifier: GPL-3.0-or-later
// Media URL helpers used by MediaOverlay. The launcher currently only
// renders images - any URL from `screenshotUrls` is treated as an image.
//
// Kept as a thin module so callers don't have to import the type from
// inside a component, and so future video/etc. support can re-introduce
// `classifyMedia` without churning every call site.

export interface ClassifiedMedia {
  kind: 'image';
  url: string;
}

export function classifyMedia(url: string): ClassifiedMedia {
  return { kind: 'image', url };
}
