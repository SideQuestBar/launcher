// SPDX-License-Identifier: GPL-3.0-or-later
import { createContext, createMemo, type JSX, useContext } from 'solid-js';
import { createStore, produce, type SetStoreFunction } from 'solid-js/store';
import {
  type Category,
  DEFAULT_UI_CONFIG,
  type Game,
  type LauncherView,
  type UiConfig,
} from '../types';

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
  /**
   * When set, the launcher hides the category-cycle controls and
   * restricts the carousel to games whose `categoryId` matches this id.
   * Driven by MQTT (`lock_category` / `unlock_category` actions); the
   * frontend never mutates it directly.
   */
  lockedCategoryId: string | null;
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
  setLockedCategoryId: (id: string | null) => void;
  setLaunchingGame: (game: Game | null) => void;
  setLaunching: (v: boolean) => void;
  setIngameMenuActive: (v: boolean) => void;
  setPlaytimes: (totals: Record<string, number>) => void;
  setIdleActive: (v: boolean) => void;
  /**
   * Derived accessor: the games visible in the carousel. Only-game mode
   * narrows the list to that single game; otherwise the selected category
   * filter applies. Shared by App, GameCarousel, CenterPanel, MediaOverlay
   * and the store's own actions so the derivation exists exactly once.
   */
  filteredGames: () => Game[];
  /** Derived accessor: `filteredGames()[selectedGameIndex]`. */
  currentGame: () => Game | undefined;
}

type LauncherStore = [LauncherState, LauncherActions];

const LauncherContext = createContext<LauncherStore>();

/**
 * Games the idle slideshow is allowed to show.
 *
 * The screensaver is the one surface that would otherwise advertise the
 * whole catalogue while an operator has narrowed the cabinet down - and
 * because dismissing a slide selects the game it was showing, an
 * out-of-scope slide is a way *into* a category the operator hid. So the
 * same restrictions the carousel obeys apply here.
 *
 * Deliberately NOT `filteredGames()`: outside of a restriction the
 * slideshow spans every category, not just the selected one.
 */
export function slideshowGames(state: LauncherState): Game[] {
  if (state.onlyGameId !== null) return state.games.filter((g) => g.id === state.onlyGameId);
  if (state.lockedCategoryId !== null)
    return state.games.filter((g) => g.categoryId === state.lockedCategoryId);
  return state.games;
}

/**
 * Single source of truth for "may the idle slideshow run at all?", shared
 * by the idle timer, the post-game re-arm in `useGameLifecycle` and the
 * MQTT `slideshow_triggered` handler so the three can't drift apart.
 *
 * Deliberately excludes `idleTimeoutSecs` - that gate belongs to the
 * automatic idle timer (and the auto-close path it drives), not to an
 * operator explicitly asking for the slideshow over MQTT.
 */
export function canShowSlideshow(state: LauncherState): boolean {
  if (state.locked) return false;
  // only_game mode: the screensaver would loop a single slide forever,
  // which is worse than nothing.
  if (state.onlyGameId !== null) return false;
  return slideshowGames(state).length > 0;
}

/**
 * Apply the configured UI scale by setting `--ui-scale` on `:root`. The CSS
 * (`html { font-size: clamp(... ) }`) multiplies its `vw`-derived size by
 * this variable, so every `rem`-based dimension scales accordingly. Values
 * outside 0.5–2.0 are clamped to keep the launcher legible.
 */
function applyUiScale(scale: number) {
  const safe = Number.isFinite(scale) ? Math.max(0.5, Math.min(2.0, scale)) : 1;
  if (typeof document !== 'undefined') {
    document.documentElement.style.setProperty('--ui-scale', String(safe));
  }
}

/**
 * Globally accessible store snapshot exposed in dev/test builds only.
 * Handy for manual debugging from the devtools console
 * (`window.__APP_STATE__` / `window.__APP_ACTIONS__`) without round-tripping
 * through the DOM.
 *
 * Stripped from production via the `import.meta.env.DEV` gate at the
 * assignment site below.
 */
declare global {
  interface Window {
    __APP_STATE__?: LauncherState;
    __APP_ACTIONS__?: LauncherActions;
  }
}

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
    lockedCategoryId: null,
    uiConfig: DEFAULT_UI_CONFIG,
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
        (rawSetState as (...a: Parameters<typeof rawSetState>) => void)(...args);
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

  const filteredGames = createMemo(() => {
    if (state.onlyGameId !== null) return state.games.filter((g) => g.id === state.onlyGameId);
    return state.games.filter((g) => g.categoryId === state.selectedCategoryId);
  });

  const currentGame = createMemo(() => filteredGames()[state.selectedGameIndex]);

  const actions: LauncherActions = {
    setView(view) {
      setState('view', view);
    },

    setUiConfig(cfg) {
      setState('uiConfig', cfg);
      applyUiScale(cfg.uiScale);
    },

    setData(games, categories) {
      const sorted = [...categories].sort((a, b) => a.sortOrder - b.sortOrder);
      setState(
        produce((s) => {
          s.games = games;
          s.categories = sorted;
          // Preserve a previously-applied locked-category if it survived
          // the games/categories reload - otherwise fall back to the
          // first sorted category as the selection seed.
          if (s.lockedCategoryId && sorted.some((c) => c.id === s.lockedCategoryId)) {
            s.selectedCategoryId = s.lockedCategoryId;
          } else {
            if (s.lockedCategoryId) {
              // Locked id no longer exists in this config - drop it.
              s.lockedCategoryId = null;
            }
            s.selectedCategoryId = sorted[0]?.id ?? '';
          }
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
          // Locked-category mode pins the carousel to one category. A
          // request for a game outside it (an idle slide that slipped
          // through, a stale MQTT id, …) must never switch the user into
          // a category the operator hid.
          if (s.lockedCategoryId !== null && game.categoryId !== s.lockedCategoryId) return;
          if (game.categoryId !== s.selectedCategoryId) {
            s.selectedCategoryId = game.categoryId;
          }
          // Solid recomputes stale memos on read even mid-`produce`, so this
          // already reflects the category switch above.
          const idx = filteredGames().findIndex((g) => g.id === id);
          if (idx >= 0) s.selectedGameIndex = idx;
          s.selectedScreenshotIndex = 0;
        }),
      );
    },

    navigateCarousel(dir) {
      setState(
        produce((s) => {
          if (s.onlyGameId !== null) return;
          // Solid recomputes stale memos on read even mid-`produce`, so the
          // shared derivation is safe to use here.
          const total = filteredGames().length;
          if (total === 0) return;
          const delta = dir === 'right' ? 1 : -1;
          s.selectedGameIndex = (((s.selectedGameIndex + delta) % total) + total) % total;
          s.selectedScreenshotIndex = 0;
        }),
      );
    },

    navigateScreenshot(dir) {
      const total = currentGame()?.screenshotUrls.length ?? 0;
      if (total === 0) return;
      setState(
        produce((s) => {
          const delta = dir === 'down' ? 1 : -1;
          s.selectedScreenshotIndex =
            (((s.selectedScreenshotIndex + delta) % total) + total) % total;
        }),
      );
    },

    navigateCategory(dir) {
      setState(
        produce((s) => {
          // Suppress category cycling when only-game OR locked-category
          // is active - both modes pin the carousel to a fixed scope.
          if (s.onlyGameId !== null) return;
          if (s.lockedCategoryId !== null) return;
          const total = s.categories.length;
          if (total === 0) return;
          const currentIdx = s.categories.findIndex((c) => c.id === s.selectedCategoryId);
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

    setLockedCategoryId(id) {
      setState(
        produce((s) => {
          s.lockedCategoryId = id;
          // When a category is locked, snap the selection onto that
          // category and reset to its first game so the next render
          // doesn't briefly show the previously-selected category.
          if (id !== null) {
            const cat = s.categories.find((c) => c.id === id);
            if (cat) {
              s.selectedCategoryId = cat.id;
              s.selectedGameIndex = 0;
              s.selectedScreenshotIndex = 0;
            }
          }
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

    filteredGames,
    currentGame,
  };

  // Expose the store on window in dev/test builds for manual inspection
  // from the devtools console. SolidJS reactivity is preserved because
  // we're handing out the live store proxy.
  if (import.meta.env.DEV && typeof window !== 'undefined') {
    window.__APP_STATE__ = state;
    window.__APP_ACTIONS__ = actions;
  }

  return (
    <LauncherContext.Provider value={[state, actions]}>{props.children}</LauncherContext.Provider>
  );
}

export function useLauncherStore(): LauncherStore {
  const ctx = useContext(LauncherContext);
  if (!ctx) throw new Error('useLauncherStore must be used within LauncherStoreProvider');
  return ctx;
}
