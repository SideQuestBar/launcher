// SPDX-License-Identifier: GPL-3.0-or-later
export type Launcher =
  | { type: 'executable'; path: string; args: string[] }
  | { type: 'steam'; appId: number }
  | { type: 'pcsx2'; isoPath: string; extraArgs?: string[] }
  | { type: 'duckstation'; isoPath: string; extraArgs?: string[] }
  | {
      type: 'proton';
      exe: string;
      prefix?: string;
      extraEnv?: Record<string, string>;
      extraArgs?: string[];
    };

export interface Game {
  id: string;
  title: string;
  developer: string;
  publisher?: string;
  players: string;
  country: string;
  releaseDate: string;
  coverUrl?: string;
  logoUrl?: string;
  backgroundUrl?: string;
  screenshotUrls: string[];
  qrUrl?: string;
  qrLabel?: string;
  categoryId: string;
  launcher: Launcher;
  /** Each string is one paragraph of the description. */
  description: string[];
  tags?: string[];
  /**
   * Optional per-game help text in Markdown. Shown in the in-game menu →
   * Help when set; falls back to the general launcher help otherwise.
   */
  helpMd?: string;
}

export interface Category {
  id: string;
  label: string;
  sortOrder: number;
}

export type ControllerAction =
  | 'nav_left'
  | 'nav_right'
  | 'nav_up'
  | 'nav_down'
  | 'lb'
  | 'rb'
  | 'a'
  | 'b'
  | 'x'
  | 'y'
  | 'home';

export interface NotchConfig {
  /** URL to an image shown in the notch (supports `game-asset://`). */
  image?: string | null;
  /** Short text label shown in the notch. */
  text?: string | null;
}

export interface IdleModeConfig {
  /**
   * Seconds of inactivity before idle handling kicks in (slideshow when no
   * game is running, "still there?" prompt while a game is running). `0`
   * disables idle handling entirely.
   */
  idleTimeoutSecs: number;
  /**
   * Slideshow only - extra seconds the very first slide stays on screen
   * before the normal per-slide rotation kicks in.
   */
  startDelaySecs: number;
  /** Slideshow only - seconds each slide stays on screen before advancing. */
  slideDurationSecs: number;
  /**
   * Slideshow only - constant text rendered at the bottom of every slide.
   * Empty string hides the label.
   */
  bottomLabel: string;
  /**
   * In-game prompt only - seconds the "still there?" countdown waits for
   * input before auto-closing the running game.
   */
  autoCloseCountdownSecs: number;
  /**
   * In-game prompt only - grace period in seconds after a game is launched
   * during which the prompt is suppressed. Prevents the auto-close from
   * firing while the game is still on its loading / splash screens.
   */
  postLaunchGraceSecs: number;
}

/**
 * Per-section toggles for the in-game menu (the menu shown when the user
 * presses Guide on a running game). Each entry defaults to visible; setting
 * the flag to `false` hides that item from the menu list.
 */
export interface InGameMenuConfig {
  showSettings: boolean;
  showHelp: boolean;
  showAboutGame: boolean;
}

export type TimeFormat = '24h' | '12h';

export interface UiConfig {
  languages: string[] | null;
  allowVolumeControl: boolean;
  allowRestart: boolean;
  allowRestartLauncher: boolean;
  allowShutdown: boolean;
  enableProfiles: boolean;
  showClock: boolean;
  /** Clock display format. Defaults to 24h. Only relevant when showClock is true. */
  timeFormat: TimeFormat;
  /**
   * UI scale multiplier applied to the root font-size. Defaults to 1.0.
   * Values outside 0.5–2.0 are clamped on the frontend.
   */
  uiScale: number;
  launchDelaySecs: number;
  enablePlaytimeTracking: boolean;
  idleMode: IdleModeConfig;
  inGameMenu: InGameMenuConfig;
  notch: NotchConfig | null;
}

/**
 * Canonical pre-boot `UiConfig`. The store seeds itself with this object
 * until `get_ui_config` resolves at startup; test fixtures spread it
 * (`{ ...DEFAULT_UI_CONFIG, <overrides> }`) instead of hand-rolling copies.
 */
export const DEFAULT_UI_CONFIG: UiConfig = {
  languages: null,
  allowVolumeControl: true,
  allowRestart: true,
  allowRestartLauncher: true,
  allowShutdown: true,
  enableProfiles: false,
  showClock: false,
  timeFormat: '24h',
  uiScale: 1,
  launchDelaySecs: 5,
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

export interface ControllerInputPayload {
  action: ControllerAction;
  gamepadId: number;
}

export interface ControllerConnectionPayload {
  gamepadId: number;
  name: string;
  connected: boolean;
}

export interface GameStartedPayload {
  gameId: string;
}

export interface GameStoppedPayload {
  gameId: string;
  exitCode: number | null;
}

export type LauncherView = 'loading' | 'main' | 'settings' | 'media' | 'playing' | 'easter-egg';

/**
 * Sub-phase displayed inside the `playing` view.
 *  - `launching`: the game has been launched but isn't reporting "started" yet
 *    (loading screens, splash, etc.). The view shows a launching spinner.
 *  - `playing`: the game is up and running; the in-game menu is available.
 *  - `exiting`: a stop has been requested and we're waiting for the process to
 *    actually exit. The view shows a closing spinner.
 */
export type PlayingPhase = 'launching' | 'playing' | 'exiting';

/**
 * Sub-view within the playing menu. `null` means the menu's root list is
 * shown; the named values render the per-game help or about-game panels.
 */
export type PlayingSubView = null | 'help' | 'about-game';

export interface LockChangedPayload {
  locked: boolean;
}

export interface OnlyGameChangedPayload {
  onlyGameId: string | null;
}

export interface LockedCategoryChangedPayload {
  lockedCategoryId: string | null;
}

/**
 * Shape of `src-tauri/licenses.json`, generated by
 * `scripts/generate-licenses.ts` and returned verbatim by
 * `get_licenses_content`. The frontend renders the three lists as tables
 * so the column headers can be translated via the i18n dictionary
 * instead of being baked into a markdown file.
 */
export interface LicenseAsset {
  name: string;
  author: string;
  license: string;
  url: string;
}

export interface LicenseDependency {
  name: string;
  version: string;
  license: string;
  url: string;
}

export interface LicensesData {
  generatedAt: string;
  pkgVersion: string;
  assets: LicenseAsset[];
  js: LicenseDependency[];
  rust: LicenseDependency[];
}

/**
 * Typed error returned by Tauri command handlers.
 * Mirrors the `LauncherError` enum in `src-tauri/src/types.rs`.
 *
 * The `message` field is omitted for variants that don't carry a payload
 * (`alreadyRunning`, `lockPoisoned`).
 */
export type LauncherError =
  | { kind: 'gameNotFound'; message: string }
  | { kind: 'alreadyRunning' }
  | { kind: 'processSpawnFailed'; message: string }
  | { kind: 'lockPoisoned' }
  | { kind: 'io'; message: string }
  | { kind: 'unsupportedPlatform'; message: string }
  | { kind: 'other'; message: string };
