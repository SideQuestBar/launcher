// SPDX-License-Identifier: GPL-3.0-or-later
import pkg from '../../package.json';

export const USER_AGENT = `side-launcher-cli/${pkg.version} (+https://github.com/SideQuestBar/launcher)`;

export async function fetchOk(url: string, init: RequestInit = {}): Promise<Response> {
  const res = await fetch(url, {
    ...init,
    headers: { 'User-Agent': USER_AGENT, ...(init.headers ?? {}) },
  });
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  return res;
}

export async function urlExists(url: string): Promise<boolean> {
  try {
    const res = await fetch(url, { method: 'HEAD', headers: { 'User-Agent': USER_AGENT } });
    return res.ok;
  } catch {
    return false;
  }
}
