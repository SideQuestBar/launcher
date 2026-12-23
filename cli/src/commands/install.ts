// SPDX-License-Identifier: GPL-3.0-or-later
import fs from 'node:fs';
import path from 'node:path';
import { parseArgs } from 'node:util';
import { addGameToCategory } from '../lib/config-categories';
import { cleanup, locate } from '../lib/locate';
import { formatReport, validatePackage } from '../lib/package';
import { defaultGamesDir, IGNORED_NAMES } from '../lib/paths';
import { error, fail, info, usage, warn } from '../lib/ui';

export const INSTALL_USAGE = `Usage: side-launcher-cli install <package.zip|folder> [options]

Validates a package and copies it to <games-dir>/<id>/.

  --games-dir <dir>    where packages live (default: ./games next to a
                       ./config.yaml, else the launcher's app data games/)
  --id <id>            install under this game id
  --force              replace an existing package with the same id
  --category <name>    also list the game under this category (id or label;
                       a new label creates the category) in config.yaml
  --config <file>      the config.yaml to edit (default: next to games-dir)`;

/** Copies `root` to `<gamesDir>/<id>` via a temp sibling + rename. */
export function installPackage(root: string, id: string, gamesDir: string, force: boolean): string {
  const dest = path.join(gamesDir, id);
  // A link that leads nowhere is in the way, too.
  const installed = fs.lstatSync(dest, { throwIfNoEntry: false }) !== undefined;
  if (installed) {
    if (!force) fail(`'${dest}' already exists - pass --force to replace it`);
    warn(`warning: replacing the existing package at ${dest} (its files are deleted)`);
  }
  fs.mkdirSync(gamesDir, { recursive: true });
  const staging = path.join(gamesDir, `.${id}.install-${process.pid}`);
  const old = path.join(gamesDir, `.${id}.old-${process.pid}`);
  // What a run that was cut off left behind.
  for (const name of fs.readdirSync(gamesDir))
    if (name.startsWith(`.${id}.`) && /^(install|old)-\d+$/.test(name.slice(id.length + 2)))
      fs.rmSync(path.join(gamesDir, name), { recursive: true, force: true });
  try {
    // `realpath`, or a link to the package folder would be copied as a link.
    fs.cpSync(fs.realpathSync(root), staging, { recursive: true, verbatimSymlinks: true });
    for (const junk of IGNORED_NAMES)
      fs.rmSync(path.join(staging, junk), { recursive: true, force: true });
    if (installed) fs.renameSync(dest, old);
    fs.renameSync(staging, dest);
  } finally {
    fs.rmSync(staging, { recursive: true, force: true });
  }
  fs.rmSync(old, { recursive: true, force: true });
  return dest;
}

export function categoryHint(id: string): string {
  return (
    `Add '${id}' to a category in config.yaml so it shows up in the carousel:\n\n` +
    `categories:\n  - label: ...\n    games: [..., ${id}]\n\n` +
    'Then restart the launcher.'
  );
}

/**
 * Replaces config.yaml by renaming a new file over it: the launcher doesn't
 * start with half a config, which is what a full disk leaves of one written in
 * place. Owner and permissions stay, as the file holds the station's token.
 */
function writeConfig(configPath: string, text: string): void {
  const file = fs.realpathSync(configPath);
  const { mode, uid, gid } = fs.statSync(file);
  const temp = path.join(path.dirname(file), `.${path.basename(file)}.${process.pid}.tmp`);
  try {
    const fd = fs.openSync(temp, 'w', 0o600);
    try {
      fs.writeFileSync(fd, text);
      const created = fs.fstatSync(fd);
      if (created.uid !== uid || created.gid !== gid) fs.fchownSync(fd, uid, gid);
      fs.fchmodSync(fd, mode & 0o777);
      fs.fsyncSync(fd);
    } finally {
      fs.closeSync(fd);
    }
    fs.renameSync(temp, file);
  } catch (err) {
    fs.rmSync(temp, { force: true });
    throw err;
  }
}

/** Edits config.yaml; returns the message to show. */
export function addToCategory(configPath: string, category: string, id: string): string {
  if (!fs.existsSync(configPath)) fail(`${configPath} does not exist`);
  const result = addGameToCategory(fs.readFileSync(configPath, 'utf8'), category, id);
  if (result.status === 'already-listed')
    return `'${id}' is already listed in category '${result.categoryId}'.`;
  writeConfig(configPath, result.text);
  const verb = result.status === 'created' ? 'created category' : 'added to category';
  return `${path.basename(configPath)}: ${verb} '${result.categoryId}' with '${id}'. Restart the launcher.`;
}

export async function runInstall(argv: string[]): Promise<number> {
  const { values, positionals } = parseArgs({
    args: argv,
    options: {
      'games-dir': { type: 'string' },
      id: { type: 'string' },
      force: { type: 'boolean', default: false },
      category: { type: 'string' },
      config: { type: 'string' },
      help: { type: 'boolean', short: 'h' },
    },
    allowPositionals: true,
  });
  if (values.help) {
    info(INSTALL_USAGE);
    return 0;
  }
  if (positionals.length !== 1) usage(INSTALL_USAGE);

  const located = await locate(positionals[0]);
  try {
    const id = values.id ?? located.id;
    const report = validatePackage(located.root, id);
    report.dir = positionals[0];
    info(formatReport(report));
    if (report.errors.length > 0) {
      error('\nNot installed: fix the errors above first.');
      return 1;
    }
    const gamesDir = path.resolve(values['games-dir'] ?? defaultGamesDir());
    const dest = installPackage(located.root, id, gamesDir, values.force);
    info(`\nInstalled to ${dest}`);
    if (values.category) {
      const configPath = path.resolve(
        values.config ?? path.join(path.dirname(gamesDir), 'config.yaml'),
      );
      try {
        info(addToCategory(configPath, values.category, id));
      } catch (err) {
        const reason = (err as Error).message;
        error(`'${id}' is installed, but not listed in '${values.category}': ${reason}`);
        info(categoryHint(id));
        return 1;
      }
    } else {
      info(categoryHint(id));
    }
    return 0;
  } finally {
    cleanup(located);
  }
}
