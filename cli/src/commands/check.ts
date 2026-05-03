// SPDX-License-Identifier: GPL-3.0-or-later
import { parseArgs } from 'node:util';
import { cleanup, expandInputs, locate } from '../lib/locate';
import { formatReport, validatePackage } from '../lib/package';
import { CliError, error, info, usage } from '../lib/ui';

export const CHECK_USAGE = `Usage: side-launcher-cli check <package.zip|folder|games-folder>... [--id <id>]

Validates packages without installing anything and exits 1 when any is
invalid. A folder without its own manifest.yaml is treated as a games
library: every sub-folder that has one is checked.

  --id <id>   use this game id instead of the folder / zip name`;

export async function runCheck(argv: string[]): Promise<number> {
  const { values, positionals } = parseArgs({
    args: argv,
    options: { id: { type: 'string' }, help: { type: 'boolean', short: 'h' } },
    allowPositionals: true,
  });
  if (values.help) {
    info(CHECK_USAGE);
    return 0;
  }
  if (positionals.length === 0) usage(CHECK_USAGE);

  let exit = 0;
  for (const input of expandInputs(positionals)) {
    let located: Awaited<ReturnType<typeof locate>>;
    try {
      located = await locate(input);
    } catch (err) {
      if (!(err instanceof CliError)) throw err;
      error(`INVALID  ${input}\n  error:   ${err.message}`);
      exit = 1;
      continue;
    }
    try {
      const report = validatePackage(located.root, values.id ?? located.id);
      report.dir = input;
      info(formatReport(report));
      if (report.errors.length > 0) exit = 1;
    } finally {
      cleanup(located);
    }
  }
  return exit;
}
