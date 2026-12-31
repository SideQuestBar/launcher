// SPDX-License-Identifier: GPL-3.0-or-later
export type Launcher =
  | { type: 'executable'; path: string; args: string[]; workingDir?: string | null }
  | { type: 'steam'; appId: number; args?: string[] }
  | { type: 'pcsx2'; isoPath: string; extraArgs?: string[] | null; memoryCards?: string | null }
  | {
      type: 'duckstation';
      isoPath: string;
      extraArgs?: string[] | null;
      memoryCards?: string | null;
    }
  | {
      type: 'proton';
      exe: string;
      prefix?: string | null;
      extraEnv?: Record<string, string>;
      extraArgs?: string[] | null;
    };

/**
 * One way of starting a game (e.g. "Story mode", "Versus"). Mirrors
 * `LaunchOption` in `src-tauri/src/types.rs`; the launcher fields are
 * flattened in.
 */
export type LaunchOption = Launcher & {
  /** `id` in the manifest, what categories name the option by; null without one. */
  id?: string | null;
  label: string | null;
  description: string | null;
  /** `launch/<n>.jpg` from the game package (n = 1-based position). */
  imageUrl: string | null;
  /**
   * `type: personal-save` in the manifest: the game's first PCSX2 /
   * DuckStation option, started on the signed-in player's own memory cards.
   */
  personalSave: boolean;
  /**
   * Where progress starts in a game with saved progression; null = the
   * player's own save when signed in, the station's otherwise. `common`: a
   * preset with `keepProgress`, the game's common save for everybody.
   */
  save?: 'own' | 'new' | 'shared' | 'preset' | 'common' | null;
  /** Id of the SideQuest platform leaderboard shown next to this option. */
  leaderboard?: string | null;
  /** Whether a guest is asked to sign in first (`signIn`); absent = `optional`. */
  signIn?: SignInChoice;
  /** The in-game menu offers to restart it (`restartable`). */
  restartable?: boolean;
};

/** `SignIn` in `src-tauri/src/types.rs`. */
export type SignInChoice = 'required' | 'suggested' | 'optional';

/**
 * Canonical `controllerLayout` keys, in display order. Mirrors
 * `CONTROLLER_LAYOUT_KEYS` in `src-tauri/src/games.rs`.
 */
export const CONTROLLER_LAYOUT_KEYS = [
  'a',
  'b',
  'x',
  'y',
  'lb',
  'rb',
  'lt',
  'rt',
  'leftStick',
  'rightStick',
  'leftStickPress',
  'rightStickPress',
  'dpad',
  'dpadUp',
  'dpadDown',
  'dpadLeft',
  'dpadRight',
  'view',
  'menu',
] as const;

export type ControllerLayoutKey = (typeof CONTROLLER_LAYOUT_KEYS)[number];

export interface Game {
  /** The package folder name under `games/`. */
  id: string;
  title: string;
  developer: string;
  publisher?: string | null;
  players: string;
  /** Country codes (or free text) - a game can be a co-production. */
  country: string[];
  releaseDate: string;
  coverUrl?: string | null;
  logoUrl?: string | null;
  backgroundUrl?: string | null;
  screenshotUrls: string[];
  qrUrl?: string | null;
  qrLabel?: string | null;
  /** Each string is one paragraph of the description. */
  description: string[];
  tags?: string[];
  /** Never empty - packages without a launch option are rejected at load. */
  launchOptions: LaunchOption[];
  /** Button → action label. Empty when the package doesn't describe its controls. */
  controllerLayout: Partial<Record<ControllerLayoutKey, string>>;
  /**
   * The package's `help.md`. Shown in the in-game menu → Help together with
   * the controller layout; the general launcher help is the fallback when
   * the game has neither.
   */
  helpMd?: string | null;
  /** Keeps the signed-in player's progress (`saves`, or a personal-save option). */
  savedProgress?: boolean;
  /**
   * A draft an admin tries out (remote management): in no category, shown in
   * the Preview tab to the players the platform names (`player.previews`).
   */
  preview?: boolean;
}

export interface Category {
  id: string;
  label: string;
  /** Games in carousel order. A game may appear in several categories. */
  gameIds: string[];
  /**
   * Game id → the launch options this category shows for it, as indices into
   * `game.launchOptions`, in display order. No entry: all of them.
   */
  shownOptions?: Record<string, number[]>;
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
  | 'home'
  /** Start during a game, which it belongs to: a sign of life, nothing else. */
  | 'start'
  /** View / Back button: the player panel (sign in, sign out). */
  | 'view'
  /** Right trigger: favourite the selected game (signed-in players). */
  | 'rt'
  /** Right stick pressed in: the leaderboard's next period. */
  | 'rs'
  /** Right stick up / down: scrolls what is next to the in-game menu. */
  | 'scroll_up'
  | 'scroll_down';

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
  /** UI language code. Unknown codes fall back to English. */
  language: string;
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
  /** Backend-only: draw on the CPU (read before the webview exists). */
  softwareRendering: boolean;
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
  language: 'en',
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
  softwareRendering: false,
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
  /** `restartable` of the launch option it was started with. */
  restartable: boolean;
  /** The number of that option (0-based), and the option itself. */
  option: number;
  launchOption: LaunchOption | null;
}

/** The launch option the running game was started with. */
export interface StartedOption {
  index: number;
  option: LaunchOption;
}

export interface GameStoppedPayload {
  gameId: string;
  exitCode: number | null;
  /** Closed to be started again: `game_started` or `game_restart_failed` follows. */
  restarting: boolean;
  /** The signed-in player's save has something new in it. */
  progressSaved: boolean;
}

export interface GameRestartFailedPayload {
  gameId: string;
  error: LauncherError;
}

export type LauncherView =
  'loading' | 'main' | 'settings' | 'media' | 'playing' | 'easter-egg' | 'account';

/** The player signed in on the station (`remote.player` on the backend). */
export interface PlayerInfo {
  id: string;
  name: string;
  image: string | null;
}

/** The signed-in player's save of a game: one per game. */
export interface PlayerSave {
  game: string;
  updatedAt: string | null;
}

/** A game in the player's statistics; `title` comes from the platform. */
export interface PlayedGame {
  game: string;
  title: string;
  endedAt: string | null;
  playtimeSecs: number;
}

/** The signed-in player's all-time play on every station. */
export interface PlayerStats {
  playtimeSecs: number;
  sessions: number;
  games: number;
  lastPlayed: PlayedGame | null;
  mostPlayed: PlayedGame | null;
  /** Game id → seconds; null from an older platform. */
  playtimeByGame?: Record<string, number> | null;
}

/** `player_changed` event payload. */
export interface PlayerChangedPayload {
  player: PlayerInfo | null;
  /** Game ids: last played by the player first, then most recently added. */
  favorites: string[];
  /** The games the player has a save of. */
  saves: PlayerSave[];
  /** Null for guests, before the first heartbeat, and from an older platform. */
  stats: PlayerStats | null;
  /** Preview packages the player may see and launch here (admins). */
  previews: string[];
  /** Why the player was signed out (`user`, `idle`, `replaced`, …), else null. */
  reason: string | null;
}

/** `get_player_state`. `enabled` is false without remote player sign-in. */
export interface PlayerSnapshot extends PlayerChangedPayload {
  enabled: boolean;
  idleSignOutSecs: number;
  /** Personal-save launch options are usable here (`cloudSaves`). */
  personalSaves: boolean;
}

/** `player_login_start`: what the sign-in QR code shows. */
export interface PlayerLogin {
  id: string;
  /** Typed in at `<site>/link` when the QR code can't be scanned. */
  code: string;
  url: string;
  expiresAt: string;
  pollIntervalSecs: number;
}

export type PlayerLoginStatus = 'pending' | 'expired' | 'cancelled' | 'claimed' | 'approved';

export interface PlayerUiState {
  enabled: boolean;
  idleSignOutSecs: number;
  /** Without it, personal-save launch options are hidden. */
  personalSaves: boolean;
  info: PlayerInfo | null;
  favorites: string[];
  saves: PlayerSave[];
  stats: PlayerStats | null;
  previews: string[];
  /** A short message about the player (signed out, favourite failed, …). */
  notice: string | null;
}

export const DEFAULT_PLAYER_STATE: PlayerUiState = {
  enabled: false,
  idleSignOutSecs: 0,
  personalSaves: false,
  info: null,
  favorites: [],
  saves: [],
  stats: null,
  previews: [],
  notice: null,
};

/**
 * Sub-phase displayed inside the `playing` view.
 *  - `launching`: the game has been launched but isn't reporting "started" yet
 *    (loading screens, splash, etc.). The view shows a launching spinner.
 *  - `playing`: the game is up and running; the in-game menu is available.
 *  - `exiting`: a stop has been requested and we're waiting for the process to
 *    actually exit. The view shows a closing spinner.
 */
export type PlayingPhase = 'launching' | 'playing' | 'exiting';

/** What the in-game menu shows next to its entries; LB / RB switch it. */
export type PlayingTab = 'help' | 'leaderboard' | 'about';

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
 * (`alreadyRunning`, `cancelled`, `lockPoisoned`).
 */
export type LauncherError =
  | { kind: 'gameNotFound'; message: string }
  | { kind: 'launchOptionNotFound'; message: string }
  | { kind: 'alreadyRunning' }
  | { kind: 'cancelled' }
  | { kind: 'processSpawnFailed'; message: string }
  | { kind: 'lockPoisoned' }
  | { kind: 'io'; message: string }
  | { kind: 'unsupportedPlatform'; message: string }
  | { kind: 'savesUnavailable'; message: string }
  | { kind: 'player'; message: string }
  | { kind: 'other'; message: string };
