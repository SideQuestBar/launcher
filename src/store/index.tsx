// SPDX-License-Identifier: GPL-3.0-or-later
import { createContext, createMemo, type JSX, useContext } from 'solid-js';
import { createStore, produce, type SetStoreFunction } from 'solid-js/store';
import { applyLanguage, t } from '../i18n';
import { hasSameLaunchOptions, type LaunchTile, launchTiles } from '../lib/launchTiles';
import {
  type Category,
  DEFAULT_PLAYER_STATE,
  DEFAULT_UI_CONFIG,
  type Game,
  type LauncherView,
  type PlayerUiState,
  type UiConfig,
} from '../types';

/** A launch waiting for a guest to sign in (a launch option's `signIn`). */
export interface SignInLaunch {
  gameId: string;
  /** Index into the game's `launchOptions`. */
  optionIndex: number;
  slot: number | null;
  /** `suggested`: X starts it without signing in. */
  guest: boolean;
}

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
   * restricts the carousel to the games listed in this category.
   * Driven by MQTT (`lock_category` / `unlock_category` actions); the
   * frontend never mutates it directly.
   */
  lockedCategoryId: string | null;
  uiConfig: UiConfig;
  /**
   * Whether the launch-options picker is open over the carousel. Only ever
   * true for a game with more than one picker tile; any change of the
   * selected game closes it.
   */
  launchPickerOpen: boolean;
  /** Focused tile in the launch-options picker (0-based, see `launchTiles`). */
  selectedLaunchOptionIndex: number;
  launchingGame: Game | null;
  /** Launch option `launchingGame` will start with (0-based). */
  launchingOptionIndex: number;
  /** The player's slot (1-3) a personal-save launch starts on, else null. */
  launchingSlot: number | null;
  launching: boolean;
  ingameMenuActive: boolean;
  playtimes: Record<string, number>;
  idleActive: boolean;
  /** The signed-in player (remote player sign-in). */
  player: PlayerUiState;
  /** The account panel is open to sign in before this launch. Cleared when it closes. */
  signInToLaunch: SignInLaunch | null;
}

export interface LauncherActions {
  setView: (view: LauncherView) => void;
  /** Opens the account panel to sign in before `launch`. */
  askSignInToLaunch: (launch: SignInLaunch) => void;
  setData: (games: Game[], categories: Category[]) => void;
  /**
   * The library changed while the launcher runs (`library_changed`): the new
   * games and categories, keeping the selected tab, game and launch option
   * wherever they still exist.
   */
  reloadData: (games: Game[], categories: Category[]) => void;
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
  openLaunchPicker: () => void;
  closeLaunchPicker: () => void;
  navigateLaunchOption: (dir: 'left' | 'right') => void;
  setLaunchingGame: (game: Game | null, optionIndex?: number, slot?: number | null) => void;
  setLaunching: (v: boolean) => void;
  setIngameMenuActive: (v: boolean) => void;
  setPlaytimes: (totals: Record<string, number>) => void;
  setIdleActive: (v: boolean) => void;
  /**
   * Merge player fields. A change of the signed-in player or the favourites
   * rebuilds the Favourites category.
   */
  setPlayer: (patch: Partial<PlayerUiState>) => void;
  /**
   * Derived accessor: the games visible in the carousel. Only-game mode
   * narrows the list to that single game; otherwise the selected
   * category's game list applies, in its configured order. Shared by App, GameCarousel, CenterPanel, MediaOverlay
   * and the store's own actions so the derivation exists exactly once.
   */
  filteredGames: () => Game[];
  /** Derived accessor: `filteredGames()[selectedGameIndex]`. */
  currentGame: () => Game | undefined;
  /** Derived accessor: the launch-options picker tiles of `currentGame()`. */
  currentLaunchTiles: () => LaunchTile[];
  /** The selected game's launch options on offer in the selected category; `undefined`: all. */
  currentShownOptions: () => number[] | undefined;
}

type LauncherStore = [LauncherState, LauncherActions];

const LauncherContext = createContext<LauncherStore>();

/** Id of the implicit tab shown when the config defines no categories. */
export const ALL_GAMES_CATEGORY_ID = 'all';

/** Id of the signed-in player's Favourites tab. */
export const FAVORITES_CATEGORY_ID = 'player-favorites';

/**
 * `base` with the player's Favourites tab in front: the favourites that are
 * installed here and listed in some category (a game the operator keeps out
 * of every category stays hidden), in the player's order. No tab without a
 * player or without such a game.
 */
export function withFavorites(
  base: Category[],
  favorites: string[] | null,
  label: string,
): Category[] {
  if (!favorites) return base;
  const listed = new Set(base.flatMap((c) => c.gameIds));
  const gameIds = favorites.filter((id, i) => listed.has(id) && favorites.indexOf(id) === i);
  if (gameIds.length === 0) return base;
  return [{ id: FAVORITES_CATEGORY_ID, label, gameIds }, ...base];
}

/** Id of the Preview tab: drafts the signed-in admin can try out here. */
export const PREVIEW_CATEGORY_ID = 'player-previews';

/**
 * `base` with a Preview tab in front: the preview packages loaded here that
 * the signed-in player may see (`previews`, from the platform), by title. No
 * tab without such a game.
 */
export function withPreviews(
  base: Category[],
  games: Game[],
  previews: string[],
  label: string,
): Category[] {
  const gameIds = games
    .filter((g) => g.preview && previews.includes(g.id))
    .sort((a, b) => a.title.localeCompare(b.title))
    .map((g) => g.id);
  if (gameIds.length === 0) return base;
  return [{ id: PREVIEW_CATEGORY_ID, label, gameIds }, ...base];
}

/**
 * The loaded categories without preview packages, which only ever show in
 * the Preview tab.
 */
export function withoutPreviews(categories: Category[], games: Game[]): Category[] {
  const previews = new Set(games.filter((g) => g.preview).map((g) => g.id));
  if (previews.size === 0) return categories;
  return categories.map((c) => ({ ...c, gameIds: c.gameIds.filter((id) => !previews.has(id)) }));
}

/**
 * The tabs of the loaded `categories`, previews left out. No categories
 * configured: one implicit tab with every game, so a fresh install shows its
 * packages without any config editing.
 */
function loadedCategories(games: Game[], categories: Category[]): Category[] {
  const listed = games.filter((g) => !g.preview);
  if (categories.length > 0 || listed.length === 0) return withoutPreviews(categories, games);
  return [
    {
      id: ALL_GAMES_CATEGORY_ID,
      label: t('categories.all'),
      gameIds: [...listed].sort((a, b) => a.title.localeCompare(b.title)).map((g) => g.id),
    },
  ];
}

/**
 * The launch options of `gameId` on offer in `categoryId`, as indices into
 * its `launchOptions`; `undefined` for all of them. The player's own tabs
 * (Favourites, Preview) and a game shown outside its category offer what the
 * categories listing it do between them.
 */
export function shownOptions(
  categories: Category[],
  categoryId: string | null,
  gameId: string,
): number[] | undefined {
  const loaded = categories.filter(
    (c) => c.id !== FAVORITES_CATEGORY_ID && c.id !== PREVIEW_CATEGORY_ID,
  );
  const own = loaded.find((c) => c.id === categoryId);
  if (own?.gameIds.includes(gameId)) return own.shownOptions?.[gameId];
  const lists = loaded
    .filter((c) => c.gameIds.includes(gameId))
    .map((c) => c.shownOptions?.[gameId]);
  if (lists.length === 0 || lists.some((l) => l === undefined)) return undefined;
  return [...new Set(lists.flatMap((l) => l ?? []))].sort((a, b) => a - b);
}

/** Games of `categoryId`, in category order. Unknown ids yield `[]`. */
export function categoryGames(state: LauncherState, categoryId: string | null): Game[] {
  const cat = state.categories.find((c) => c.id === categoryId);
  if (!cat) return [];
  return cat.gameIds.flatMap((id) => state.games.find((g) => g.id === id) ?? []);
}

/**
 * The game the cabinet is restricted to over MQTT (`only_game`). `undefined`
 * also while that game is gone: a restriction to it would leave the screen
 * empty, with no button that helps.
 */
export function onlyGame(state: LauncherState): Game | undefined {
  if (state.onlyGameId === null) return undefined;
  return state.games.find((g) => g.id === state.onlyGameId);
}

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
  const only = onlyGame(state);
  if (only) return [only];
  if (state.lockedCategoryId !== null) return categoryGames(state, state.lockedCategoryId);
  // Games outside every category are hidden from the carousel, so they
  // stay out of the screensaver too (dismissing a slide selects its game).
  const listed = new Set(state.categories.flatMap((c) => c.gameIds));
  return state.games.filter((g) => listed.has(g.id));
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
  if (onlyGame(state)) return false;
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
    launchPickerOpen: false,
    selectedLaunchOptionIndex: 0,
    launchingGame: null,
    launchingOptionIndex: 0,
    launchingSlot: null,
    launching: false,
    ingameMenuActive: false,
    playtimes: {},
    idleActive: false,
    player: DEFAULT_PLAYER_STATE,
    signInToLaunch: null,
  });

  // Categories as loaded; `state.categories` is these plus the Preview and Favourites tabs.
  let baseCategories: Category[] = [];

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
    const only = onlyGame(state);
    return only ? [only] : categoryGames(state, state.selectedCategoryId);
  });

  const currentGame = createMemo(() => filteredGames()[state.selectedGameIndex]);
  const currentShownOptions = createMemo(() => {
    const game = currentGame();
    return game ? shownOptions(state.categories, state.selectedCategoryId, game.id) : undefined;
  });
  const currentLaunchTiles = createMemo(() => {
    const game = currentGame();
    return game ? launchTiles(game, state.player, currentShownOptions()) : [];
  });

  /**
   * Rebuilds `s.categories` from the loaded ones, the favourites and the
   * previews, keeping the selected tab where it still exists.
   */
  const applyFavorites = (s: LauncherState) => {
    s.categories = withPreviews(
      withFavorites(
        baseCategories,
        s.player.info ? s.player.favorites : null,
        t('categories.favorites'),
      ),
      s.games,
      s.player.info ? s.player.previews : [],
      t('categories.preview'),
    );
    const selected = s.categories.some((c) => c.id === s.selectedCategoryId);
    if (!selected && s.categories.length > 0 && s.selectedCategoryId !== '') {
      s.selectedCategoryId = s.categories[0].id;
      s.selectedGameIndex = 0;
      resetLaunchPicker(s);
    }
  };

  /** Any change of the selected game invalidates the picker. */
  const resetLaunchPicker = (s: LauncherState) => {
    s.launchPickerOpen = false;
    s.selectedLaunchOptionIndex = 0;
  };

  /**
   * Selects `gameId` where the changed lists have it now. If they don't, what
   * was open for it closes, and the game that took its place is selected.
   */
  const reselectGame = (s: LauncherState, gameId: string | undefined) => {
    // Solid recomputes stale memos on read even mid-`produce`.
    const games = filteredGames();
    const idx = games.findIndex((g) => g.id === gameId);
    if (idx >= 0) {
      s.selectedGameIndex = idx;
      return;
    }
    s.selectedGameIndex = Math.max(0, Math.min(s.selectedGameIndex, games.length - 1));
    s.selectedScreenshotIndex = 0;
    resetLaunchPicker(s);
  };

  const actions: LauncherActions = {
    setView(view) {
      setState(
        produce((s) => {
          s.view = view;
          if (view !== 'account') s.signInToLaunch = null;
        }),
      );
    },

    askSignInToLaunch(launch) {
      setState(
        produce((s) => {
          s.signInToLaunch = launch;
          s.view = 'account';
        }),
      );
    },

    setUiConfig(cfg) {
      setState('uiConfig', cfg);
      applyUiScale(cfg.uiScale);
      applyLanguage(cfg.language);
    },

    setData(games, categories) {
      const sorted = loadedCategories(games, categories);
      baseCategories = sorted;
      setState(
        produce((s) => {
          s.games = games;
          s.categories = sorted;
          applyFavorites(s);
          resetLaunchPicker(s);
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
            s.selectedCategoryId = s.categories[0]?.id ?? '';
          }
          s.selectedGameIndex = 0;
        }),
      );
    },

    reloadData(games, categories) {
      const keptGameId = currentGame()?.id;
      const keptTiles = currentLaunchTiles().length;
      const waiting = state.games.find((g) => g.id === state.signInToLaunch?.gameId);
      baseCategories = loadedCategories(games, categories);
      setState(
        produce((s) => {
          s.games = games;
          if (waiting && !hasSameLaunchOptions(games, waiting)) s.signInToLaunch = null;
          applyFavorites(s);
          if (s.lockedCategoryId && !s.categories.some((c) => c.id === s.lockedCategoryId)) {
            s.lockedCategoryId = null;
          }
          // The launcher may have started with no game at all.
          if (!s.categories.some((c) => c.id === s.selectedCategoryId)) {
            s.selectedCategoryId = s.categories[0]?.id ?? '';
            s.selectedGameIndex = 0;
          }
          reselectGame(s, keptGameId);
          const screenshots = currentGame()?.screenshotUrls.length ?? 0;
          if (s.selectedScreenshotIndex >= screenshots) s.selectedScreenshotIndex = 0;
          if (currentLaunchTiles().length !== keptTiles) resetLaunchPicker(s);
        }),
      );
    },

    setSelectedCategory(id) {
      setState(
        produce((s) => {
          s.selectedCategoryId = id;
          s.selectedGameIndex = 0;
          s.selectedScreenshotIndex = 0;
          resetLaunchPicker(s);
        }),
      );
    },

    setSelectedGameIndex(idx) {
      setState(
        produce((s) => {
          s.selectedGameIndex = idx;
          s.selectedScreenshotIndex = 0;
          resetLaunchPicker(s);
        }),
      );
    },

    selectGameById(id) {
      setState(
        produce((s) => {
          // In only-game mode there's only one game in the carousel and the
          // category concept doesn't apply, so just reset the screenshot and
          // bail.
          if (onlyGame(s)) {
            s.selectedScreenshotIndex = 0;
            return;
          }
          const inCategory = (catId: string) =>
            s.categories.some((c) => c.id === catId && c.gameIds.includes(id));
          // Locked-category mode pins the carousel to one category. A
          // request for a game outside it (an idle slide that slipped
          // through, a stale MQTT id, …) must never switch the user into
          // a category the operator hid.
          if (s.lockedCategoryId !== null && !inCategory(s.lockedCategoryId)) return;
          // A game can sit in several categories: stay on the current tab
          // when it's there, otherwise jump to the first tab listing it.
          if (!inCategory(s.selectedCategoryId)) {
            const home = s.categories.find((c) => c.gameIds.includes(id));
            if (!home) return;
            s.selectedCategoryId = home.id;
          }
          // Solid recomputes stale memos on read even mid-`produce`, so this
          // already reflects the category switch above.
          const idx = filteredGames().findIndex((g) => g.id === id);
          if (idx >= 0) s.selectedGameIndex = idx;
          s.selectedScreenshotIndex = 0;
          resetLaunchPicker(s);
        }),
      );
    },

    navigateCarousel(dir) {
      setState(
        produce((s) => {
          if (onlyGame(s)) return;
          // Solid recomputes stale memos on read even mid-`produce`, so the
          // shared derivation is safe to use here.
          const total = filteredGames().length;
          if (total === 0) return;
          const delta = dir === 'right' ? 1 : -1;
          s.selectedGameIndex = (((s.selectedGameIndex + delta) % total) + total) % total;
          s.selectedScreenshotIndex = 0;
          resetLaunchPicker(s);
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
          if (onlyGame(s)) return;
          if (s.lockedCategoryId !== null) return;
          const total = s.categories.length;
          if (total === 0) return;
          const currentIdx = s.categories.findIndex((c) => c.id === s.selectedCategoryId);
          const delta = dir === 'next' ? 1 : -1;
          const nextIdx = (((currentIdx + delta) % total) + total) % total;
          s.selectedCategoryId = s.categories[nextIdx].id;
          s.selectedGameIndex = 0;
          s.selectedScreenshotIndex = 0;
          resetLaunchPicker(s);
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
          resetLaunchPicker(s);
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
              resetLaunchPicker(s);
            }
          }
        }),
      );
    },

    openLaunchPicker() {
      // A single option launches straight away; the picker would be noise.
      if (currentLaunchTiles().length < 2) return;
      setState(
        produce((s) => {
          s.launchPickerOpen = true;
          s.selectedLaunchOptionIndex = 0;
        }),
      );
    },

    closeLaunchPicker() {
      setState(produce(resetLaunchPicker));
    },

    navigateLaunchOption(dir) {
      const total = currentLaunchTiles().length;
      if (!state.launchPickerOpen || total === 0) return;
      const delta = dir === 'right' ? 1 : -1;
      setState(
        'selectedLaunchOptionIndex',
        (((state.selectedLaunchOptionIndex + delta) % total) + total) % total,
      );
    },

    setLaunchingGame(game, optionIndex = 0, slot = null) {
      setState(
        produce((s) => {
          s.launchingGame = game;
          s.launchingOptionIndex = game ? optionIndex : 0;
          s.launchingSlot = game ? slot : null;
        }),
      );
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

    setPlayer(patch) {
      // Signing in or out turns a personal-save tile into slot tiles and
      // back: keep the focus on the same launch option.
      const focusedOption = state.launchPickerOpen
        ? currentLaunchTiles()[state.selectedLaunchOptionIndex]?.optionIndex
        : undefined;
      const keptGameId = currentGame()?.id;
      setState(
        produce((s) => {
          const playerChanged = 'info' in patch && patch.info?.id !== s.player.info?.id;
          const rebuild = playerChanged || 'favorites' in patch || 'previews' in patch;
          s.player = { ...s.player, ...patch };
          if (rebuild) {
            applyFavorites(s);
            reselectGame(s, keptGameId);
          }
        }),
      );
      if (state.launchPickerOpen && focusedOption !== undefined) {
        const tiles = currentLaunchTiles();
        if (tiles.length < 2) {
          setState(produce(resetLaunchPicker));
          return;
        }
        const index = tiles.findIndex((tile) => tile.optionIndex === focusedOption);
        setState('selectedLaunchOptionIndex', Math.max(0, index));
      }
    },

    filteredGames,
    currentGame,
    currentLaunchTiles,
    currentShownOptions,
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
