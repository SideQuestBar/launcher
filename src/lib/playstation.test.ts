// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from 'vitest';
import { launchOption, makeGame } from '../test-utils';
import type { LaunchOption } from '../types';
import { playStationConsole } from './playstation';

const emulated = (type: 'pcsx2' | 'duckstation') =>
  launchOption({ type, isoPath: '/g/game.iso' } as Partial<LaunchOption>);

describe('playStationConsole', () => {
  it('goes by the launch option the game was started with', () => {
    const game = makeGame({ launchOptions: [emulated('pcsx2'), emulated('duckstation')] });
    expect(playStationConsole(game, game.launchOptions[0])).toBe('PlayStation 2');
    expect(playStationConsole(game, game.launchOptions[1])).toBe('PlayStation');
  });

  it("counts a challenge's own program when the game runs in an emulator otherwise", () => {
    const challenge = launchOption({ type: 'executable' });
    const ps2 = makeGame({ launchOptions: [emulated('pcsx2'), challenge] });
    expect(playStationConsole(ps2, challenge)).toBe('PlayStation 2');
    expect(playStationConsole(makeGame({ launchOptions: [challenge] }), challenge)).toBeNull();
    // Started over MQTT by an older backend: the option isn't known.
    expect(playStationConsole(ps2, null)).toBe('PlayStation 2');
  });

  it('leaves the PC version of such a game alone', () => {
    const steam = launchOption({ type: 'steam', appId: 1 } as Partial<LaunchOption>);
    const game = makeGame({ launchOptions: [emulated('pcsx2'), steam] });
    expect(playStationConsole(game, steam)).toBeNull();
  });
});
