// SPDX-License-Identifier: GPL-3.0-or-later
import { Save } from 'lucide-solid';
import { createMemo, For, Show } from 'solid-js';
import { useCarouselWindow } from '../hooks/useCarouselWindow';
import { t } from '../i18n';
import type { LaunchTile } from '../lib/launchTiles';
import { tileImageUrl } from '../lib/media';
import { savedText } from '../lib/progress';
import type { Game, LaunchOption } from '../types';
import s from './LaunchOptionsPicker.module.css';

interface Props {
  game: Game;
  tiles: LaunchTile[];
  selectedIndex: number;
  /** Mouse / touch: activate the clicked tile. */
  onLaunch: (index: number) => void;
  /** Somebody is signed in, and their progress is kept. */
  keepsProgress?: boolean;
}

export function launchOptionLabel(option: LaunchOption, index: number): string {
  // Always in the launcher's own words: packages from before 1.2 still name several saves.
  if (option.personalSave) return t('launchOptions.personalSave');
  if (!option.label && option.save === 'own') return t('launchOptions.own');
  if (!option.label && option.save === 'new') return t('launchOptions.new');
  if (!option.label && option.save === 'shared') return t('launchOptions.shared');
  return option.label ?? t('launchOptions.optionFallback', { n: String(index + 1) });
}

/** What becomes of the progress, for an option without a description. */
function saveHint(tile: LaunchTile, signedIn: boolean): string | null {
  if (tile.ownSave) return t('launchOptions.ownHint');
  if (tile.option.save === 'new')
    return signedIn ? t('launchOptions.newHint') : t('launchOptions.newGuestHint');
  if (tile.option.save === 'shared') return t('launchOptions.sharedHint');
  if (tile.option.save === 'preset') return t('launchOptions.presetHint');
  if (tile.option.save === 'common') return t('launchOptions.commonHint');
  return null;
}

/** Under the label of a tile that asks a guest to sign in first. */
export function signInNote(tile: LaunchTile): string | null {
  if (tile.signInFirst === 'required') return t('launchOptions.signInRequired');
  if (tile.signInFirst === 'suggested')
    return tile.option.leaderboard
      ? t('launchOptions.signInForLeaderboard')
      : t('launchOptions.signInSuggested');
  return null;
}

/**
 * Under the tiles. The same words for every personal-save option, whatever its
 * manifest says: what is kept, and where, is the launcher's doing.
 */
function details(tile: LaunchTile, signedIn: boolean): string | null {
  if (tile.signIn) return t('launchOptions.signInForSaves');
  if (tile.option.personalSave) return t('launchOptions.ownHint');
  return tile.option.description ?? saveHint(tile, signedIn);
}

/**
 * Secondary carousel of a game's launch options, shown over the game
 * carousel when the game has more than one tile. Input is routed by
 * `dispatchAction` (left/right, A, B / up); this component only renders.
 */
export default function LaunchOptionsPicker(props: Props) {
  const focused = createMemo(() => props.tiles[props.selectedIndex]);

  const row = useCarouselWindow(
    () => props.selectedIndex,
    () => props.tiles.length,
  );
  const translateX = createMemo(() => `calc(${-row.first()} * (var(--tile) + var(--tile-gap)))`);

  return (
    <section class={s.picker} aria-label={t('launchOptions.title')}>
      <header class={s.header}>
        <span class={s.heading}>{t('launchOptions.title')}</span>
        <span class={s.gameTitle}>{props.game.title}</span>
      </header>

      <div class={s.viewport} ref={row.ref}>
        <div class={s.track} style={{ transform: `translateX(${translateX()})` }}>
          <For each={props.tiles}>
            {(tile, i) => (
              <button
                type="button"
                class={s.tile}
                classList={{ [s.selected]: i() === props.selectedIndex }}
                aria-current={i() === props.selectedIndex}
                onClick={() => props.onLaunch(i())}
              >
                <Show
                  when={tile.option.imageUrl ?? props.game.coverUrl}
                  fallback={
                    <span class={s.tileNumber} aria-hidden="true">
                      {i() + 1}
                    </span>
                  }
                >
                  {(src) => <img src={tileImageUrl(src())} alt="" loading="lazy" />}
                </Show>
                <span class={s.tileLabel}>
                  {launchOptionLabel(tile.option, tile.optionIndex)}
                  <Show when={tile.ownSave}>
                    <span class={s.tileMeta}>
                      <Show when={tile.filled} fallback={t('launchOptions.noSave')}>
                        <Save size={13} />
                        {savedText(tile.savedAt)}
                      </Show>
                    </span>
                  </Show>
                  <Show when={signInNote(tile)}>
                    {(note) => <span class={s.tileMeta}>{note()}</span>}
                  </Show>
                </span>
              </button>
            )}
          </For>
        </div>
      </div>

      <div class={s.details}>
        <Show when={focused()}>
          {(tile) => (
            <Show when={details(tile(), props.keepsProgress ?? false)}>
              {(text) => <p class={s.description}>{text()}</p>}
            </Show>
          )}
        </Show>
      </div>
    </section>
  );
}
