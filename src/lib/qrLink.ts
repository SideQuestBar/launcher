// SPDX-License-Identifier: GPL-3.0-or-later

/**
 * Whether a QR code can hold the link: the largest takes 2,953 bytes, and
 * drawing a longer text throws. side-launcher-cli imports it as well, to say
 * so to the developer.
 */
export function fitsQrCode(url: string): boolean {
  return new TextEncoder().encode(url).length <= 2953;
}
