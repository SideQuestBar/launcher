#!/usr/bin/env bun
// SPDX-License-Identifier: GPL-3.0-or-later
// side-launcher-cli - create, validate, pack and install SideLauncher game packages.

import pkg from '../package.json';
import { CHECK_USAGE, runCheck } from './commands/check';
import { INSTALL_USAGE, runInstall } from './commands/install';
import { ITCH_USAGE, runItch } from './commands/itch';
import { NEW_USAGE, runNew } from './commands/new';
import { PACK_USAGE, runPack } from './commands/pack';
import { runSteam, STEAM_USAGE } from './commands/steam';
import { CliError, error, info } from './lib/ui';

const USAGE = `side-launcher-cli ${pkg.version} - SideLauncher game packages

Usage: side-launcher-cli <command> [options]

Commands:
  new       create a package folder interactively
  steam     scaffold a package from a Steam store page
  itch      scaffold a package from an itch.io game page
  check     validate packages (zip, folder or a whole games folder)
  pack      zip a validated package, ready to send
  install   validate and install a package into a launcher's games folder

Run \`side-launcher-cli <command> --help\` for the command's options.
Format reference: docs/game-packages.md in the launcher repository.`;

const COMMANDS: Record<string, { run: (argv: string[]) => Promise<number>; usage: string }> = {
  new: { run: runNew, usage: NEW_USAGE },
  steam: { run: runSteam, usage: STEAM_USAGE },
  itch: { run: runItch, usage: ITCH_USAGE },
  check: { run: runCheck, usage: CHECK_USAGE },
  pack: { run: runPack, usage: PACK_USAGE },
  install: { run: runInstall, usage: INSTALL_USAGE },
};

export async function main(argv: string[]): Promise<number> {
  const [command, ...rest] = argv;
  if (!command || command === 'help' || command === '-h' || command === '--help') {
    info(USAGE);
    return command ? 0 : 2;
  }
  if (command === '--version' || command === '-v' || command === 'version') {
    info(pkg.version);
    return 0;
  }
  const entry = COMMANDS[command];
  if (!entry) {
    error(`unknown command '${command}'\n`);
    info(USAGE);
    return 2;
  }
  try {
    return await entry.run(rest);
  } catch (err) {
    if (err instanceof CliError) {
      error(err.message);
      if (err.exitCode === 2) info(`\n${entry.usage}`);
      return err.exitCode;
    }
    if (
      err instanceof TypeError &&
      'code' in err &&
      String(err.code).startsWith('ERR_PARSE_ARGS')
    ) {
      error(err.message);
      info(`\n${entry.usage}`);
      return 2;
    }
    // A store that can't be reached, a full disk, a file that can't be read.
    error(err instanceof Error ? err.message : String(err));
    return 1;
  }
}

if (import.meta.main) {
  process.exit(await main(Bun.argv.slice(2)));
}
