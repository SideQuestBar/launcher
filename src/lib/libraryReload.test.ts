// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from 'vitest';
import { createLibraryReloader } from './libraryReload';

const tick = () => new Promise((resolve) => setTimeout(resolve, 0));

function deferredLoads() {
  const finish: (() => void)[] = [];
  const load = () =>
    new Promise<void>((resolve) => {
      finish.push(resolve);
    });
  return { load, finish };
}

describe('createLibraryReloader', () => {
  it('waits for the first load, then runs once for the requests made meanwhile', async () => {
    const { load, finish } = deferredLoads();
    const reloader = createLibraryReloader(load);
    reloader.request();
    reloader.request();
    await tick();
    expect(finish).toHaveLength(0);

    reloader.start();
    await tick();
    expect(finish).toHaveLength(1);
    finish[0]();
    await tick();
    expect(finish).toHaveLength(1);
  });

  it('runs one more load for any number of requests during a load', async () => {
    const { load, finish } = deferredLoads();
    const reloader = createLibraryReloader(load);
    reloader.start();
    reloader.request();
    await tick();
    expect(finish).toHaveLength(1);

    reloader.request();
    reloader.request();
    await tick();
    expect(finish).toHaveLength(1);
    finish[0]();
    await tick();
    expect(finish).toHaveLength(2);
    finish[1]();
    await tick();
    expect(finish).toHaveLength(2);
  });

  it('keeps reloading after a failed load', async () => {
    let calls = 0;
    const reloader = createLibraryReloader(async () => {
      calls++;
      if (calls === 1) throw new Error('backend gone');
    });
    reloader.start();
    reloader.request();
    await tick();
    reloader.request();
    await tick();
    expect(calls).toBe(2);
  });
});
