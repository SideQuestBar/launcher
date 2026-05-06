// SPDX-License-Identifier: GPL-3.0-or-later
import { createContext, type JSX, useContext } from 'solid-js';
import { createStore, produce, type SetStoreFunction } from 'solid-js/store';
import type { Category, Game, LauncherView, UiConfig } from '../types';

export interface LauncherState {
  view: LauncherView;
  games: Game[];
  categories: Category[];
  selectedCategoryId: string;
  selectedGameIndex: number;
  selectedScreenshotIndex: number;
  controllerCount: number;
  gameRunning: boolean;
  runningGameId: string | null;
  locked: boolean;
  onlyGameId: string | null;
  uiConfig: UiConfig;
  launchingGame: Game | null;
  launching: boolean;
  ingameMenuActive: boolean;
  playtimes: Record<string, number>;
  idleActive: boolean;
}

export interface LauncherActions {
  setView: (view: LauncherView) => void;
  setData: (games: Game[], categories: Category[]) => void;
  setUiConfig: (cfg: UiConfig) => void;
  setSelectedCategory: (id: string) => void;
  setSelectedGameIndex: (idx: number) => void;
  /**
   * Select a game by id. If the game lives in a different category than the
   * currently selected one, the category is switched too. No-op if the game
   * isn't found in the loaded list.
   */
  selectGameById: (id: string) => void;
  navigateCarousel: (dir: 'left' | 'right') => void;
  navigateCategory: (dir: 'prev' | 'next') => void;
  navigateScreenshot: (dir: 'up' | 'down') => void;
  setControllerCount: (n: number) => void;
  adjustControllerCount: (delta: number) => void;
  setGameRunning: (running: boolean, gameId?: string | null) => void;
  setLocked: (locked: boolean) => void;
  setOnlyGameId: (id: string | null) => void;
  setLaunchingGame: (game: Game | null) => void;
  setLaunching: (v: boolean) => void;
  setIngameMenuActive: (v: boolean) => void;
  setPlaytimes: (totals: Record<string, number>) => void;
  setIdleActive: (v: boolean) => void;
}

type LauncherStore = [LauncherState, LauncherActions];

const LauncherContext = createContext<LauncherStore>();

export function LauncherStoreProvider(props: { children: JSX.Element }) {
  const [state, rawSetState] = createStore<LauncherState>({
    view: 'loading',
    games: [],
    categories: [],
    selectedCategoryId: '',
    selectedGameIndex: 0,
    selectedScreenshotIndex: 0,
    controllerCount: 0,
    gameRunning: false,
    runningGameId: null,
    locked: false,
    onlyGameId: null,
    uiConfig: {
      languages: null,
      allowVolumeControl: true,
      allowRestart: true,
      allowRestartLauncher: true,
      allowShutdown: true,
      enableProfiles: false,
      showClock: false,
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
    },
    launchingGame: null,
    launching: false,
    ingameMenuActive: false,
    playtimes: {},
    idleActive: false,
  });

  const setState: SetStoreFunction<LauncherState> = !import.meta.env.DEV
    ? rawSetState
    : (((...args: Parameters<typeof rawSetState>) => {
        const prev = JSON.parse(JSON.stringify(state)) as LauncherState;
        (rawSetState as (...a: Parameters<typeof rawSetState>) => void)(
          ...args,
        );
        const next = JSON.parse(JSON.stringify(state)) as LauncherState;
        const changed = (Object.keys(next) as (keyof LauncherState)[]).filter(
          (k) => JSON.stringify(prev[k]) !== JSON.stringify(next[k]),
        );
        if (changed.length) {
          console.group('%c[Store]', 'color: #9b59b6; font-weight: bold');
          for (const k of changed) {
            console.log(`  %c${k}`, 'color: #e67e22', prev[k], '→', next[k]);
          }
          console.groupEnd();
        }
      }) as SetStoreFunction<LauncherState>);

  const actions: LauncherActions = {
    setView(view) {
      setState('view', view);
    },

    setUiConfig(cfg) {
      setState('uiConfig', cfg);
    },

    setData(games, categories) {
      const sorted = [...categories].sort((a, b) => a.sortOrder - b.sortOrder);
      setState(
        produce((s) => {
          s.games = games;
          s.categories = sorted;
          s.selectedCategoryId = sorted[0]?.id ?? '';
          s.selectedGameIndex = 0;
        }),
      );
    },

    setSelectedCategory(id) {
      setState(
        produce((s) => {
          s.selectedCategoryId = id;
          s.selectedGameIndex = 0;
          s.selectedScreenshotIndex = 0;
        }),
      );
    },

    setSelectedGameIndex(idx) {
      setState(
        produce((s) => {
          s.selectedGameIndex = idx;
          s.selectedScreenshotIndex = 0;
        }),
      );
    },

    selectGameById(id) {
      setState(
        produce((s) => {
          // In only-game mode there's only one game in the carousel and the
          // category concept doesn't apply, so just reset the screenshot and
          // bail.
          if (s.onlyGameId !== null) {
            s.selectedScreenshotIndex = 0;
            return;
          }
          const game = s.games.find((g) => g.id === id);
          if (!game) return;
          if (game.categoryId !== s.selectedCategoryId) {
            s.selectedCategoryId = game.categoryId;
          }
          const filtered = s.games.filter(
            (g) => g.categoryId === s.selectedCategoryId,
          );
          const idx = filtered.findIndex((g) => g.id === id);
          if (idx >= 0) s.selectedGameIndex = idx;
          s.selectedScreenshotIndex = 0;
        }),
      );
    },

    navigateCarousel(dir) {
      setState(
        produce((s) => {
          if (s.onlyGameId !== null) return;
          const total = s.games.filter(
            (g) => g.categoryId === s.selectedCategoryId,
          ).length;
          if (total === 0) return;
          const delta = dir === 'right' ? 1 : -1;
          s.selectedGameIndex =
            (((s.selectedGameIndex + delta) % total) + total) % total;
          s.selectedScreenshotIndex = 0;
        }),
      );
    },

    navigateScreenshot(dir) {
      setState(
        produce((s) => {
          const game =
            s.onlyGameId !== null
              ? s.games.find((g) => g.id === s.onlyGameId)
              : s.games.filter((g) => g.categoryId === s.selectedCategoryId)[
                  s.selectedGameIndex
                ];
          const total =
            (game?.trailerYoutubeId ? 1 : 0) +
            (game?.screenshotUrls.length ?? 0);
          if (total === 0) return;
          const delta = dir === 'down' ? 1 : -1;
          s.selectedScreenshotIndex =
            (((s.selectedScreenshotIndex + delta) % total) + total) % total;
        }),
      );
    },

    navigateCategory(dir) {
      setState(
        produce((s) => {
          if (s.onlyGameId !== null) return;
          const total = s.categories.length;
          if (total === 0) return;
          const currentIdx = s.categories.findIndex(
            (c) => c.id === s.selectedCategoryId,
          );
          const delta = dir === 'next' ? 1 : -1;
          const nextIdx = (((currentIdx + delta) % total) + total) % total;
          s.selectedCategoryId = s.categories[nextIdx].id;
          s.selectedGameIndex = 0;
          s.selectedScreenshotIndex = 0;
        }),
      );
    },

    setControllerCount(n) {
      setState('controllerCount', n);
    },

    adjustControllerCount(delta) {
      setState(
        produce((s) => {
          s.controllerCount = Math.max(0, s.controllerCount + delta);
        }),
      );
    },

    setGameRunning(running, gameId = null) {
      setState(
        produce((s) => {
          s.gameRunning = running;
          s.runningGameId = gameId ?? null;
        }),
      );
    },

    setLocked(locked) {
      setState('locked', locked);
    },

    setOnlyGameId(id) {
      setState(
        produce((s) => {
          s.onlyGameId = id;
          s.selectedScreenshotIndex = 0;
        }),
      );
    },

    setLaunchingGame(game) {
      setState('launchingGame', game);
    },

    setLaunching(v) {
      setState('launching', v);
    },

    setIngameMenuActive(v) {
      setState('ingameMenuActive', v);
    },

    setPlaytimes(totals) {
      setState('playtimes', totals);
    },

    setIdleActive(v) {
      setState('idleActive', v);
    },
  };

  return (
    <LauncherContext.Provider value={[state, actions]}>
      {props.children}
    </LauncherContext.Provider>
  );
}

export function useLauncherStore(): LauncherStore {
  const ctx = useContext(LauncherContext);
  if (!ctx)
    throw new Error(
      'useLauncherStore must be used within LauncherStoreProvider',
    );
  return ctx;
}
