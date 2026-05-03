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
  trailerYoutubeId: string;
  qrUrl?: string;
  qrLabel?: string;
  categoryId: string;
  launcher: Launcher;
  /** Each string is one paragraph of the description. */
  description: string[];
  tags?: string[];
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
  enabled: boolean;
  timeoutSecs: number;
  /**
   * Plain media URLs played in order then looped. YouTube links are
   * auto-detected (youtube.com/watch?v=ID, youtu.be/ID, embed/ID, shorts/ID)
   * and rendered with the YouTube IFrame API; everything else (HTTP(S),
   * game-asset://) is played through Video.JS.
   */
  playlist: string[];
}

export interface UiConfig {
  languages: string[] | null;
  allowVolumeControl: boolean;
  allowRestart: boolean;
  allowShutdown: boolean;
  enableProfiles: boolean;
  showClock: boolean;
  launchDelaySecs: number;
  enablePlaytimeTracking: boolean;
  idleMode: IdleModeConfig;
  notch: NotchConfig | null;
}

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

export type LauncherView =
  | 'loading'
  | 'main'
  | 'settings'
  | 'media'
  | 'easter-egg';

export interface LockChangedPayload {
  locked: boolean;
}

export interface OnlyGameChangedPayload {
  onlyGameId: string | null;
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
  | { kind: 'other'; message: string };
