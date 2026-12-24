// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-35 - SettingsMenu. The launcher's settings overlay: a menu list whose
// system entries are config- and game-state-gated, plus help/about/licenses/
// preferences/confirm subviews driven by both a keyboard (capture) listener
// and the settings controller-input channel.

import { fireEvent } from '@solidjs/testing-library';
import { getVersion } from '@tauri-apps/api/app';
import { type InvokeArgs, invoke } from '@tauri-apps/api/core';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { applyLanguage, locale, setLocale, t } from '../i18n';
import { configureUsage, flushUsage } from '../lib/usage';
import { dispatchSettingsInput, setSettingsInitialSubView } from '../settingsEvents';
import { renderWithStore } from '../test-utils';
import SettingsMenu from './SettingsMenu';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
vi.mock('@tauri-apps/api/app', () => ({ getVersion: vi.fn() }));
vi.mock('../lib/log', () => ({
  log: { info: vi.fn(), warn: vi.fn(), error: vi.fn(), debug: vi.fn() },
  logError: vi.fn(),
}));

const flush = async () => {
  await Promise.resolve();
  await Promise.resolve();
};

const key = (k: string) => window.dispatchEvent(new KeyboardEvent('keydown', { key: k }));

beforeEach(() => {
  vi.mocked(invoke).mockReset();
  vi.mocked(invoke).mockImplementation(async (cmd: string) => {
    switch (cmd) {
      case 'get_help_content':
        return '# Help body';
      case 'get_licenses_content':
        return JSON.stringify({
          generatedAt: '',
          pkgVersion: '1.0.0',
          assets: [],
          js: [],
          rust: [],
        });
      case 'get_volume':
        return 40;
      case 'get_vibration_enabled':
        return true;
      default:
        return undefined;
    }
  });
  vi.mocked(getVersion).mockResolvedValue('1.2.3');
});

afterEach(() => {
  // Locale and the persisted prefs are global; reset so cases stay isolated.
  setLocale('en');
  localStorage.removeItem('vibration');
  setSettingsInitialSubView(null);
  vi.clearAllMocks();
});

describe('SettingsMenu - main menu', () => {
  it('lists help/about/settings plus the system actions when idle', () => {
    const { getByRole } = renderWithStore(() => <SettingsMenu />);
    // Exact names: t('menu.restart') ("Restart") is a substring of
    // t('menu.restartLauncher') ("Restart launcher"), so a regex would be
    // ambiguous.
    expect(getByRole('button', { name: t('menu.help') })).toBeInTheDocument();
    expect(getByRole('button', { name: t('menu.about') })).toBeInTheDocument();
    expect(getByRole('button', { name: t('menu.settings') })).toBeInTheDocument();
    expect(getByRole('button', { name: t('menu.restart') })).toBeInTheDocument();
    expect(getByRole('button', { name: t('menu.restartLauncher') })).toBeInTheDocument();
    expect(getByRole('button', { name: t('menu.shutdown') })).toBeInTheDocument();
  });

  it('suppresses the system actions while a game is running', () => {
    const { queryByRole } = renderWithStore(
      () => <SettingsMenu />,
      (a) => a.setGameRunning(true, 'celeste'),
    );
    expect(queryByRole('button', { name: new RegExp(t('menu.restart')) })).toBeNull();
    expect(queryByRole('button', { name: new RegExp(t('menu.shutdown')) })).toBeNull();
    expect(queryByRole('button', { name: new RegExp(t('menu.restartLauncher')) })).toBeNull();
    // Non-system entries remain.
    expect(queryByRole('button', { name: new RegExp(t('menu.help')) })).toBeInTheDocument();
  });

  // A restart lifts them, so a guest got all games back with the controller.
  it.each([
    ['one game', { onlyGameId: 'celeste', lockedCategoryId: null }],
    ['one category', { onlyGameId: null, lockedCategoryId: 'arcade' }],
  ])('offers no restart while the launcher is restricted to %s', (_, restriction) => {
    const { queryByRole } = renderWithStore(
      () => <SettingsMenu />,
      (a) => {
        a.setOnlyGameId(restriction.onlyGameId);
        a.setLockedCategoryId(restriction.lockedCategoryId);
      },
    );
    expect(queryByRole('button', { name: t('menu.restart') })).toBeNull();
    expect(queryByRole('button', { name: t('menu.restartLauncher') })).toBeNull();
    expect(queryByRole('button', { name: t('menu.shutdown') })).toBeInTheDocument();
  });

  it('opens the preferences subview when Settings is clicked', () => {
    const { getByRole, getByText } = renderWithStore(() => <SettingsMenu />);
    fireEvent.click(getByRole('button', { name: new RegExp(t('menu.settings')) }));
    expect(getByText(t('settings.title'))).toBeInTheDocument();
  });

  it('opens the confirm subview with the shutdown question', () => {
    const { getByRole, getByText } = renderWithStore(() => <SettingsMenu />);
    fireEvent.click(getByRole('button', { name: new RegExp(t('menu.shutdown')) }));
    expect(getByText(t('confirm.shutdownTitle'))).toBeInTheDocument();
    expect(getByText(t('confirm.shutdownQuestion'))).toBeInTheDocument();
  });
});

describe('SettingsMenu - controller input', () => {
  it('nav_down then A activates the focused item', () => {
    const { getByText } = renderWithStore(() => <SettingsMenu />);
    dispatchSettingsInput('nav_down'); // focus About (index 1)
    dispatchSettingsInput('a');
    expect(getByText(t('about.title'))).toBeInTheDocument();
  });

  it('B closes the menu back to the main view', () => {
    const { state } = renderWithStore(
      () => <SettingsMenu />,
      (a) => a.setView('settings'),
    );
    dispatchSettingsInput('b');
    expect(state.view).toBe('main');
  });
});

describe('SettingsMenu - keyboard routing', () => {
  it('Escape from the menu root closes the menu', () => {
    const { state } = renderWithStore(
      () => <SettingsMenu />,
      (a) => a.setView('settings'),
    );
    key('Escape');
    expect(state.view).toBe('main');
  });

  it('when opened straight into Help, Escape closes the whole menu and hides the back arrow', () => {
    // The Y-shortcut path: a one-shot hint opens directly on the help page.
    setSettingsInitialSubView('help');
    const { state, getByText, container } = renderWithStore(
      () => <SettingsMenu />,
      (a) => a.setView('settings'),
    );
    expect(getByText(t('help.title'))).toBeInTheDocument();
    // No back arrow in shortcut mode.
    expect(container.querySelector('button')).toBeNull();

    key('Escape');
    expect(state.view).toBe('main');
  });
});

describe('SettingsMenu - usage counters', () => {
  let counted: string[];
  beforeEach(() => {
    counted = [];
    configureUsage((counts) => {
      for (const c of counts) counted.push(`${c.kind}:${c.dim}`);
    });
  });
  afterEach(() => configureUsage(null));

  it('counts the menu, the screens opened from it and a changed volume once', async () => {
    const { getByRole } = renderWithStore(() => <SettingsMenu />);
    await flush();
    fireEvent.click(getByRole('button', { name: t('menu.settings') }));
    dispatchSettingsInput('nav_right');
    dispatchSettingsInput('nav_right');
    dispatchSettingsInput('nav_left');
    flushUsage();
    expect(counted).toEqual([
      'screen_open:menu',
      'screen_open:preferences',
      'setting_change:volume',
    ]);
  });

  it('counts only the screen a shortcut opened, not the menu', async () => {
    setSettingsInitialSubView('help');
    renderWithStore(() => <SettingsMenu />);
    await flush();
    flushUsage();
    expect(counted).toEqual(['screen_open:help']);
  });
});

describe('SettingsMenu - preferences', () => {
  it('adjusting the volume row pushes set_volume to the backend', async () => {
    renderWithStore(() => <SettingsMenu />);
    await flush();
    // Open preferences via the controller path: nav_down x2 → Settings
    // (index 2), A to enter. Rows are [volume, vibration] - the language
    // is fixed by config, there is no language row.
    dispatchSettingsInput('nav_down');
    dispatchSettingsInput('nav_down');
    dispatchSettingsInput('a');
    dispatchSettingsInput('nav_right');
    expect(invoke).toHaveBeenCalledWith(
      'set_volume',
      expect.objectContaining({ level: expect.any(Number) }),
    );
  });

  it('toggling the vibration row pushes set_vibration_enabled', async () => {
    renderWithStore(() => <SettingsMenu />);
    await flush();
    dispatchSettingsInput('nav_down');
    dispatchSettingsInput('nav_down');
    dispatchSettingsInput('a'); // enter preferences (volume row)
    dispatchSettingsInput('nav_down'); // vibration
    dispatchSettingsInput('nav_right'); // toggle
    expect(invoke).toHaveBeenCalledWith('set_vibration_enabled', { enabled: false });
  });

  it('has no language row and never changes the locale', async () => {
    const { queryByText } = renderWithStore(() => <SettingsMenu />);
    await flush();
    dispatchSettingsInput('nav_down');
    dispatchSettingsInput('nav_down');
    dispatchSettingsInput('a');
    dispatchSettingsInput('nav_left');
    dispatchSettingsInput('nav_down');
    dispatchSettingsInput('nav_right');
    expect(queryByText(/Language|Sprache|Langue/)).toBeNull();
    expect(locale()).toBe('en');
  });
});

describe('SettingsMenu - help follows the locale', () => {
  it('re-fetches the help page when the configured language arrives after mount', async () => {
    vi.mocked(invoke).mockImplementation(async (cmd: string, args?: InvokeArgs) => {
      if (cmd === 'get_help_content')
        return `# Help body ${String((args as Record<string, unknown> | undefined)?.locale)}`;
      if (cmd === 'get_volume') return 40;
      if (cmd === 'get_vibration_enabled') return true;
      return undefined;
    });

    const { container } = renderWithStore(() => <SettingsMenu />);
    await flush();
    expect(invoke).toHaveBeenCalledWith('get_help_content', { locale: 'en' });

    // `ui.language` is applied when get_ui_config resolves at boot, which
    // can land after the menu mounted.
    applyLanguage('de');
    await flush();

    expect(invoke).toHaveBeenCalledWith('get_help_content', { locale: 'de' });

    // Into Help - it must show the German page.
    dispatchSettingsInput('a');
    expect(container.innerHTML).toContain('Help body de');
    expect(container.innerHTML).not.toContain('Help body en');
  });
});

describe('SettingsMenu - volume fetch race', () => {
  it('a user adjustment is not overwritten by the in-flight get_volume', async () => {
    let resolveVolume: ((v: number) => void) | undefined;
    vi.mocked(invoke).mockImplementation(async (cmd: string) => {
      if (cmd === 'get_help_content') return '# Help body';
      if (cmd === 'get_vibration_enabled') return true;
      if (cmd === 'get_volume') {
        return new Promise<number>((res) => {
          resolveVolume = res;
        });
      }
      return undefined;
    });

    const { getByText, queryByText } = renderWithStore(() => <SettingsMenu />);
    await flush();

    // Reach the volume row and bump it while get_volume is still pending.
    dispatchSettingsInput('nav_down');
    dispatchSettingsInput('nav_down');
    dispatchSettingsInput('a');
    dispatchSettingsInput('nav_right');
    expect(invoke).toHaveBeenCalledWith('set_volume', { level: 55 });

    // The stale pre-adjustment value now lands - it must be ignored.
    resolveVolume?.(40);
    await flush();

    expect(getByText(t('settings.volumeValue', { value: '55' }))).toBeInTheDocument();
    expect(queryByText(t('settings.volumeValue', { value: '40' }))).toBeNull();
  });

  it('applies the fetched volume when the user has not touched the row', async () => {
    renderWithStore(() => <SettingsMenu />);
    await flush();
    dispatchSettingsInput('nav_down');
    dispatchSettingsInput('nav_down');
    dispatchSettingsInput('a');
    dispatchSettingsInput('nav_right');
    // get_volume resolved to 40 before the adjustment, so the step is 40 → 45.
    expect(invoke).toHaveBeenCalledWith('set_volume', { level: 45 });
  });
});

describe('SettingsMenu - confirm + licenses', () => {
  it('confirming a shutdown invokes system_shutdown', () => {
    const { getByRole } = renderWithStore(() => <SettingsMenu />);
    fireEvent.click(getByRole('button', { name: new RegExp(t('menu.shutdown')) }));
    dispatchSettingsInput('nav_right'); // focus Yes
    dispatchSettingsInput('a'); // confirm
    expect(invoke).toHaveBeenCalledWith('system_shutdown');
  });

  it('cancelling a shutdown does not invoke the system command', () => {
    const { getByRole, getByText } = renderWithStore(() => <SettingsMenu />);
    fireEvent.click(getByRole('button', { name: new RegExp(t('menu.shutdown')) }));
    fireEvent.click(getByText(t('confirm.no')));
    expect(invoke).not.toHaveBeenCalledWith('system_shutdown');
  });

  it('X from the About view opens the licenses view', () => {
    const { getByRole, getByText } = renderWithStore(() => <SettingsMenu />);
    fireEvent.click(getByRole('button', { name: new RegExp(t('menu.about')) }));
    dispatchSettingsInput('x');
    expect(getByText(t('about.licenses'))).toBeInTheDocument();
  });

  it('shows the load-failed message when get_licenses_content rejects', async () => {
    // Previously a rejection was swallowed into '' and only cleared the data
    // signal, leaving the licenses pane completely blank.
    vi.mocked(invoke).mockImplementation(async (cmd: string) => {
      if (cmd === 'get_licenses_content') throw new Error('no such file');
      if (cmd === 'get_help_content') return '# Help body';
      if (cmd === 'get_volume') return 40;
      if (cmd === 'get_vibration_enabled') return true;
      return undefined;
    });

    const { getByRole, getByText } = renderWithStore(() => <SettingsMenu />);
    await flush();
    fireEvent.click(getByRole('button', { name: new RegExp(t('menu.about')) }));
    dispatchSettingsInput('x');

    expect(getByText(t('licenses.loadFailed'))).toBeInTheDocument();
  });

  it('shows the load-failed message when the licenses payload is empty', async () => {
    vi.mocked(invoke).mockImplementation(async (cmd: string) => {
      if (cmd === 'get_licenses_content') return '';
      if (cmd === 'get_help_content') return '# Help body';
      if (cmd === 'get_volume') return 40;
      if (cmd === 'get_vibration_enabled') return true;
      return undefined;
    });

    const { getByRole, getByText } = renderWithStore(() => <SettingsMenu />);
    await flush();
    fireEvent.click(getByRole('button', { name: new RegExp(t('menu.about')) }));
    dispatchSettingsInput('x');

    expect(getByText(t('licenses.loadFailed'))).toBeInTheDocument();
  });
});
