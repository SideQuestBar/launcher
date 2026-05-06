// SPDX-License-Identifier: GPL-3.0-or-later
import { getVersion } from '@tauri-apps/api/app';
import { invoke } from '@tauri-apps/api/core';
import {
  HelpCircle,
  Info,
  Power,
  RefreshCcw,
  RefreshCw,
  Settings as SettingsIcon,
} from 'lucide-solid';
import { marked } from 'marked';
import {
  type Component,
  createMemo,
  createSignal,
  For,
  type JSX,
  onCleanup,
  onMount,
  Show,
} from 'solid-js';
import { type Locale, setLocale, t } from '../i18n';
import {
  consumeSettingsInitialSubView,
  registerSettingsInputHandler,
} from '../settingsEvents';
import { useLauncherStore } from '../store';
import type { UiConfig } from '../types';
import ControlHint from './ControlHint';
import s from './SettingsMenu.module.css';

type SubView = null | 'help' | 'about' | 'licenses' | 'preferences' | 'confirm';
type ConfirmTarget = 'shutdown' | 'restart' | 'restart-launcher';

const ALL_LANGUAGES = [
  { code: 'en', name: 'English' },
  { code: 'de', name: 'Deutsch' },
  { code: 'fr', name: 'Français' },
];

/**
 * Pixels scrolled per nav_up / nav_down on the help / licenses / about
 * markdown views. Roughly one short paragraph at the launcher's default
 * font size — small enough to feel responsive, big enough that holding
 * the stick for a beat doesn't feel like wading.
 */
const SCROLL_STEP_PX = 120;

/**
 * Volume step (percent) per nav_left / nav_right on the volume slider.
 * 5 % matches the granularity of most TV / sound-bar remotes.
 */
const VOLUME_STEP_PCT = 5;

interface MenuItem {
  id: string;
  label: string;
  icon: () => JSX.Element;
  action: () => void;
}

interface Language {
  code: string;
  name: string;
}

export default function SettingsMenu() {
  const [state, actions] = useLauncherStore();

  // `openedDirectly` is set when the menu was opened straight into a subview
  // via a shortcut (e.g. Y → Help). In that mode the back action closes the
  // menu instead of returning to the main settings list, so the shortcut is
  // genuinely faster than navigating through the menu. The flag is captured
  // once at mount because the value comes from a one-shot module-level hint.
  const initialSubView = consumeSettingsInitialSubView();
  const openedDirectly = initialSubView !== null;
  const [subView, setSubView] = createSignal<SubView>(initialSubView);
  const [menuIndex, setMenuIndex] = createSignal(0);
  const [confirmTarget, setConfirmTarget] =
    createSignal<ConfirmTarget>('shutdown');
  const [confirmYes, setConfirmYes] = createSignal(false);
  const [prefsIndex, setPrefsIndex] = createSignal(0);
  const [volume, setVolume] = createSignal(50);
  const [langIndex, setLangIndex] = createSignal(0);
  const [helpHtml, setHelpHtml] = createSignal('');
  const [licensesHtml, setLicensesHtml] = createSignal('');
  const [version, setVersion] = createSignal('');
  const [uiConfig, setUiConfig] = createSignal<UiConfig>({
    languages: null,
    allowVolumeControl: true,
    allowRestart: true,
    allowRestartLauncher: true,
    allowShutdown: true,
    enableProfiles: false,
    showClock: false,
    launchDelaySecs: 0,
    enablePlaytimeTracking: false,
    idleMode: {
      idleTimeoutSecs: 0,
      startDelaySecs: 0,
      slideDurationSecs: 30,
      bottomLabel: '',
      autoCloseCountdownSecs: 120,
      postLaunchGraceSecs: 300,
    },
    inGameMenu: {
      showSettings: true,
      showHelp: true,
      showAboutGame: true,
    },
    notch: null,
  });

  let scrollRef: HTMLDivElement | undefined;
  const setScrollRef = (el: HTMLDivElement) => {
    scrollRef = el;
  };

  const availableLangs = createMemo(() => {
    const cfg = uiConfig();
    if (!cfg.languages) return ALL_LANGUAGES;
    const allowed = cfg.languages;
    return ALL_LANGUAGES.filter((l) => allowed.includes(l.code));
  });

  const menuItems = createMemo<MenuItem[]>(() => {
    const cfg = uiConfig();
    const items: MenuItem[] = [
      {
        id: 'help',
        label: t('menu.help'),
        icon: () => <HelpCircle />,
        action: () => {
          if (scrollRef) scrollRef.scrollTop = 0;
          setSubView('help');
        },
      },
      {
        id: 'about',
        label: t('menu.about'),
        icon: () => <Info />,
        action: () => {
          if (scrollRef) scrollRef.scrollTop = 0;
          setSubView('about');
        },
      },
      {
        id: 'preferences',
        label: t('menu.settings'),
        icon: () => <SettingsIcon />,
        action: () => {
          setPrefsIndex(0);
          setSubView('preferences');
        },
      },
    ];
    // Launcher-wide / system-wide controls are intentionally suppressed
    // while a game is running — restarting the launcher (or the box) mid-
    // session would lose the player's progress, and the in-game menu wraps
    // the SettingsMenu so this is the cleanest choke point.
    if (!state.gameRunning) {
      if (cfg.allowRestartLauncher) {
        items.push({
          id: 'restart-launcher',
          label: t('menu.restartLauncher'),
          icon: () => <RefreshCcw />,
          action: () => {
            setConfirmTarget('restart-launcher');
            setConfirmYes(false);
            setSubView('confirm');
          },
        });
      }
      if (cfg.allowRestart) {
        items.push({
          id: 'restart',
          label: t('menu.restart'),
          icon: () => <RefreshCw />,
          action: () => {
            setConfirmTarget('restart');
            setConfirmYes(false);
            setSubView('confirm');
          },
        });
      }
      if (cfg.allowShutdown) {
        items.push({
          id: 'shutdown',
          label: t('menu.shutdown'),
          icon: () => <Power />,
          action: () => {
            setConfirmTarget('shutdown');
            setConfirmYes(false);
            setSubView('confirm');
          },
        });
      }
    }
    return items;
  });

  function close() {
    actions.setView('main');
  }

  // Back from a subview: usually returns to the main settings list, but when
  // the menu was opened as a shortcut into this subview, we close all the way
  // out so the shortcut is symmetric (Y opens, B closes).
  function backFromSubView() {
    const sv = subView();
    if (sv === 'licenses') {
      setSubView('about');
      return;
    }
    if (openedDirectly) {
      close();
      return;
    }
    setSubView(null);
  }

  function navigateMenu(delta: number) {
    const total = menuItems().length;
    if (total === 0) return;
    setMenuIndex((i) => (((i + delta) % total) + total) % total);
  }

  function selectMenuItem() {
    menuItems()[menuIndex()]?.action();
  }

  function navigatePrefs(delta: number) {
    const total = uiConfig().allowVolumeControl ? 2 : 1;
    setPrefsIndex((i) => (((i + delta) % total) + total) % total);
  }

  function adjustPref(delta: number) {
    const idx = prefsIndex();
    if (idx === 0) {
      const langs = availableLangs();
      if (langs.length === 0) return;
      const newI =
        (((langIndex() + delta) % langs.length) + langs.length) % langs.length;
      setLangIndex(newI);
      const lang = langs[newI];
      if (lang) {
        localStorage.setItem('lang', lang.code);
        setLocale(lang.code as Locale);
      }
    } else {
      const newVol = Math.max(
        0,
        Math.min(100, volume() + delta * VOLUME_STEP_PCT),
      );
      setVolume(newVol);
      invoke('set_volume', { level: newVol }).catch(console.error);
    }
  }

  function scrollContent(delta: number) {
    if (scrollRef) scrollRef.scrollTop += delta * SCROLL_STEP_PX;
  }

  function executeConfirm() {
    if (!confirmYes()) {
      setSubView(null);
      return;
    }
    switch (confirmTarget()) {
      case 'shutdown':
        invoke('system_shutdown').catch(console.error);
        break;
      case 'restart':
        invoke('system_restart').catch(console.error);
        break;
      case 'restart-launcher':
        invoke('restart_launcher').catch(console.error);
        break;
    }
  }

  function handleKey(e: KeyboardEvent) {
    const sv = subView();

    if (sv === null) {
      switch (e.key) {
        case 'ArrowUp':
          e.preventDefault();
          e.stopPropagation();
          navigateMenu(-1);
          break;
        case 'ArrowDown':
          e.preventDefault();
          e.stopPropagation();
          navigateMenu(1);
          break;
        case 'Enter':
          e.preventDefault();
          e.stopPropagation();
          selectMenuItem();
          break;
        case 'Escape':
        case 'Backspace':
          e.preventDefault();
          e.stopPropagation();
          close();
          break;
      }
    } else if (sv === 'help' || sv === 'about' || sv === 'licenses') {
      switch (e.key) {
        case 'ArrowUp':
          e.preventDefault();
          e.stopPropagation();
          scrollContent(-1);
          break;
        case 'ArrowDown':
          e.preventDefault();
          e.stopPropagation();
          scrollContent(1);
          break;
        case 'x':
          if (sv === 'about') {
            e.preventDefault();
            e.stopPropagation();
            if (scrollRef) scrollRef.scrollTop = 0;
            setSubView('licenses');
          }
          break;
        case 'Escape':
        case 'Backspace':
          e.preventDefault();
          e.stopPropagation();
          backFromSubView();
          break;
      }
    } else if (sv === 'preferences') {
      switch (e.key) {
        case 'ArrowUp':
          e.preventDefault();
          e.stopPropagation();
          navigatePrefs(-1);
          break;
        case 'ArrowDown':
          e.preventDefault();
          e.stopPropagation();
          navigatePrefs(1);
          break;
        case 'ArrowLeft':
          e.preventDefault();
          e.stopPropagation();
          adjustPref(-1);
          break;
        case 'ArrowRight':
          e.preventDefault();
          e.stopPropagation();
          adjustPref(1);
          break;
        case 'Escape':
        case 'Backspace':
          e.preventDefault();
          e.stopPropagation();
          backFromSubView();
          break;
      }
    } else if (sv === 'confirm') {
      switch (e.key) {
        case 'ArrowLeft':
          e.preventDefault();
          e.stopPropagation();
          setConfirmYes(false);
          break;
        case 'ArrowRight':
          e.preventDefault();
          e.stopPropagation();
          setConfirmYes(true);
          break;
        case 'Enter':
          e.preventDefault();
          e.stopPropagation();
          executeConfirm();
          break;
        case 'Escape':
        case 'Backspace':
          e.preventDefault();
          e.stopPropagation();
          setSubView(null);
          break;
      }
    }
  }

  onMount(() => {
    // onCleanup must be registered synchronously so SolidJS captures the reactive
    // owner. Calling it after an await loses the owner and the cleanup never fires,
    // leaving stale listeners that immediately close any subsequent menu open.
    const unregisterController = registerSettingsInputHandler((action) => {
      const sv = subView();

      if (sv === null) {
        switch (action) {
          case 'nav_up':
            navigateMenu(-1);
            break;
          case 'nav_down':
            navigateMenu(1);
            break;
          case 'a':
            selectMenuItem();
            break;
          // 'b' closes the menu; 'y' is owned by App.tsx (no race possible)
          case 'b':
            close();
            break;
        }
      } else if (sv === 'help' || sv === 'about' || sv === 'licenses') {
        switch (action) {
          case 'nav_up':
            scrollContent(-1);
            break;
          case 'nav_down':
            scrollContent(1);
            break;
          case 'x':
            if (sv === 'about') {
              if (scrollRef) scrollRef.scrollTop = 0;
              setSubView('licenses');
            }
            break;
          case 'b':
            backFromSubView();
            break;
        }
      } else if (sv === 'preferences') {
        switch (action) {
          case 'nav_up':
            navigatePrefs(-1);
            break;
          case 'nav_down':
            navigatePrefs(1);
            break;
          case 'nav_left':
            adjustPref(-1);
            break;
          case 'nav_right':
            adjustPref(1);
            break;
          case 'b':
            backFromSubView();
            break;
        }
      } else if (sv === 'confirm') {
        switch (action) {
          case 'nav_left':
            setConfirmYes(false);
            break;
          case 'nav_right':
            setConfirmYes(true);
            break;
          case 'a':
            executeConfirm();
            break;
          case 'b':
            setSubView(null);
            break;
        }
      }
    });

    onCleanup(() => {
      window.removeEventListener('keydown', handleKey, { capture: true });
      unregisterController();
    });

    const defaultConfig: UiConfig = {
      languages: null,
      allowVolumeControl: true,
      allowRestart: true,
      allowRestartLauncher: true,
      allowShutdown: true,
      enableProfiles: false,
      showClock: false,
      launchDelaySecs: 0,
      enablePlaytimeTracking: false,
      idleMode: {
        idleTimeoutSecs: 0,
        startDelaySecs: 0,
        slideDurationSecs: 30,
        bottomLabel: '',
        autoCloseCountdownSecs: 120,
        postLaunchGraceSecs: 300,
      },
      inGameMenu: {
        showSettings: true,
        showHelp: true,
        showAboutGame: true,
      },
      notch: null,
    };

    void (async () => {
      const [cfg, helpContent, licensesContent, vol, ver] = await Promise.all([
        invoke<UiConfig>('get_ui_config').catch(() => defaultConfig),
        invoke<string>('get_help_content').catch(() => ''),
        invoke<string>('get_licenses_content').catch(() => ''),
        invoke<number>('get_volume').catch(() => 50),
        getVersion().catch(() => ''),
      ]);

      setUiConfig(cfg);
      setHelpHtml(marked.parse(helpContent) as string);
      setLicensesHtml(marked.parse(licensesContent) as string);
      setVersion(ver);
      setVolume(vol);

      const savedLang = localStorage.getItem('lang') ?? 'en';
      const langs = cfg.languages
        ? ALL_LANGUAGES.filter((l) => cfg.languages?.includes(l.code) ?? false)
        : ALL_LANGUAGES;
      const savedIdx = langs.findIndex((l) => l.code === savedLang);
      if (savedIdx >= 0) setLangIndex(savedIdx);

      window.addEventListener('keydown', handleKey, { capture: true });
    })();
  });

  return (
    <div class={s.backdrop}>
      <div
        class={s.dialog}
        classList={{
          [s.dialogWide]: subView() === 'help' || subView() === 'licenses',
        }}
        role="dialog"
        aria-modal="true"
      >
        <Show when={subView() === null}>
          <MainView menuItems={menuItems()} menuIndex={menuIndex()} />
        </Show>

        <Show when={subView() === 'about'}>
          <AboutView version={version()} onBack={() => setSubView(null)} />
        </Show>

        <Show when={subView() === 'help'}>
          <HelpOrLicensesView
            kind="help"
            html={helpHtml()}
            scrollRef={setScrollRef}
            onBack={backFromSubView}
          />
        </Show>

        <Show when={subView() === 'licenses'}>
          <HelpOrLicensesView
            kind="licenses"
            html={licensesHtml()}
            scrollRef={setScrollRef}
            onBack={() => setSubView('about')}
          />
        </Show>

        <Show when={subView() === 'preferences'}>
          <PreferencesView
            prefsIndex={prefsIndex()}
            availableLangs={availableLangs()}
            langIndex={langIndex()}
            volume={volume()}
            showVolume={uiConfig().allowVolumeControl}
            onAdjustPref={adjustPref}
            onBack={backFromSubView}
          />
        </Show>

        <Show when={subView() === 'confirm'}>
          <ConfirmView
            target={confirmTarget()}
            confirmYes={confirmYes()}
            onConfirm={() => {
              setConfirmYes(true);
              executeConfirm();
            }}
            onCancel={() => {
              setConfirmYes(false);
              setSubView(null);
            }}
            onSelectNo={() => setConfirmYes(false)}
            onSelectYes={() => setConfirmYes(true)}
          />
        </Show>
      </div>
    </div>
  );
}

interface MainViewProps {
  menuItems: MenuItem[];
  menuIndex: number;
}

const MainView: Component<MainViewProps> = (props) => (
  <>
    <div class={s.title}>{t('menu.title')}</div>
    <div class={s.menuList}>
      <For each={props.menuItems}>
        {(item, idx) => (
          <button
            type="button"
            class={s.menuItem}
            classList={{ [s.menuItemFocused]: props.menuIndex === idx() }}
            onClick={() => item.action()}
          >
            <span class={s.menuIcon}>
              <item.icon />
            </span>
            {item.label}
          </button>
        )}
      </For>
    </div>
    <div class={s.hints}>
      <ControlHint controls="dpad-v" label={t('hints.navigate')} />
      <ControlHint controls="a" label={t('hints.select')} />
      <ControlHint controls={['b', 'y']} label={t('hints.close')} />
    </div>
  </>
);

interface AboutViewProps {
  version: string;
  onBack: () => void;
}

const AboutView: Component<AboutViewProps> = (props) => (
  <>
    <div class={s.subHeader}>
      <button type="button" class={s.backBtn} onClick={props.onBack}>
        ←
      </button>
      <span class={s.title}>{t('about.title')}</span>
    </div>
    <div class={s.markdownBody}>
      <h1>{t('about.heading')}</h1>
      <Show when={props.version}>
        <p>
          <strong>{t('about.version', { version: props.version })}</strong>
        </p>
      </Show>
      <p>{t('about.description')}</p>
      <p>{t('about.credit')}</p>
      <p>
        {t('about.licenseText')}{' '}
        <a
          href="https://github.com/Side-Quest-Bar/launcher"
          target="_blank"
          rel="noreferrer"
        >
          github.com/Side-Quest-Bar/launcher
        </a>
        .
      </p>
    </div>
    <div class={s.hints}>
      <ControlHint controls="x" label={t('hints.licenses')} />
      <ControlHint controls="b" label={t('hints.back')} />
      <ControlHint controls="y" label={t('hints.close')} />
    </div>
  </>
);

interface HelpOrLicensesViewProps {
  kind: 'help' | 'licenses';
  html: string;
  scrollRef: (el: HTMLDivElement) => void;
  onBack: () => void;
}

const HelpOrLicensesView: Component<HelpOrLicensesViewProps> = (props) => (
  <>
    <div class={s.subHeader}>
      <button type="button" class={s.backBtn} onClick={props.onBack}>
        ←
      </button>
      <span class={s.title}>
        {props.kind === 'help' ? t('help.title') : t('about.licenses')}
      </span>
    </div>
    <div ref={props.scrollRef} class={s.markdownBody} innerHTML={props.html} />
    <div class={s.hints}>
      <ControlHint controls="dpad-v" label={t('hints.scroll')} />
      <ControlHint controls="b" label={t('hints.back')} />
      <Show when={props.kind === 'help'}>
        <ControlHint controls="y" label={t('hints.close')} />
      </Show>
    </div>
  </>
);

interface PreferencesViewProps {
  prefsIndex: number;
  availableLangs: Language[];
  langIndex: number;
  volume: number;
  showVolume: boolean;
  onAdjustPref: (delta: number) => void;
  onBack: () => void;
}

const PreferencesView: Component<PreferencesViewProps> = (props) => (
  <>
    <div class={s.subHeader}>
      <button type="button" class={s.backBtn} onClick={props.onBack}>
        ←
      </button>
      <span class={s.title}>{t('settings.title')}</span>
    </div>

    <div class={s.prefList}>
      <div
        class={s.prefRow}
        classList={{ [s.prefRowFocused]: props.prefsIndex === 0 }}
      >
        <span class={s.prefLabel}>{t('settings.language')}</span>
        <button
          type="button"
          class={s.arrowBtn}
          onClick={() => props.onAdjustPref(-1)}
        >
          ‹
        </button>
        <span class={s.prefValue}>
          {props.availableLangs[props.langIndex]?.name ?? '—'}
        </span>
        <button
          type="button"
          class={s.arrowBtn}
          onClick={() => props.onAdjustPref(1)}
        >
          ›
        </button>
      </div>

      <Show when={props.showVolume}>
        <div
          class={s.prefRow}
          classList={{ [s.prefRowFocused]: props.prefsIndex === 1 }}
        >
          <span class={s.prefLabel}>{t('settings.volume')}</span>
          <button
            type="button"
            class={s.arrowBtn}
            onClick={() => props.onAdjustPref(-1)}
          >
            ‹
          </button>
          <span class={s.prefValue}>
            {t('settings.volumeValue', { value: String(props.volume) })}
          </span>
          <button
            type="button"
            class={s.arrowBtn}
            onClick={() => props.onAdjustPref(1)}
          >
            ›
          </button>
        </div>
      </Show>
    </div>

    <div class={s.hints}>
      <ControlHint controls="dpad-v" label={t('hints.navigate')} />
      <ControlHint controls="dpad-h" label={t('hints.adjust')} />
      <ControlHint controls="b" label={t('hints.back')} />
    </div>
  </>
);

interface ConfirmViewProps {
  target: ConfirmTarget;
  confirmYes: boolean;
  onConfirm: () => void;
  onCancel: () => void;
  onSelectNo: () => void;
  onSelectYes: () => void;
}

function confirmTitleKey(
  target: ConfirmTarget,
):
  | 'confirm.shutdownTitle'
  | 'confirm.restartTitle'
  | 'confirm.restartLauncherTitle' {
  switch (target) {
    case 'shutdown':
      return 'confirm.shutdownTitle';
    case 'restart':
      return 'confirm.restartTitle';
    case 'restart-launcher':
      return 'confirm.restartLauncherTitle';
  }
}

function confirmQuestionKey(
  target: ConfirmTarget,
):
  | 'confirm.shutdownQuestion'
  | 'confirm.restartQuestion'
  | 'confirm.restartLauncherQuestion' {
  switch (target) {
    case 'shutdown':
      return 'confirm.shutdownQuestion';
    case 'restart':
      return 'confirm.restartQuestion';
    case 'restart-launcher':
      return 'confirm.restartLauncherQuestion';
  }
}

const ConfirmView: Component<ConfirmViewProps> = (props) => (
  <>
    <div class={s.title}>{t(confirmTitleKey(props.target))}</div>
    <p class={s.confirmText}>{t(confirmQuestionKey(props.target))}</p>
    <div class={s.confirmButtons}>
      <button
        type="button"
        class={s.confirmBtn}
        classList={{ [s.confirmBtnFocused]: !props.confirmYes }}
        onClick={props.onCancel}
      >
        {t('confirm.no')}
      </button>
      <button
        type="button"
        class={s.confirmBtn}
        classList={{ [s.confirmBtnFocused]: props.confirmYes }}
        onClick={props.onConfirm}
      >
        {t('confirm.yes')}
      </button>
    </div>
    <div class={s.hints}>
      <ControlHint controls="dpad-h" label={t('hints.select')} />
      <ControlHint controls="a" label={t('hints.confirm')} />
      <ControlHint controls={['b', 'y']} label={t('hints.cancel')} />
    </div>
  </>
);
