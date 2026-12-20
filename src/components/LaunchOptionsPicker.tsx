// SPDX-License-Identifier: GPL-3.0-or-later
import { createMemo, For, Show } from 'solid-js';
import { useCarouselWindow } from '../hooks/useCarouselWindow';
import { locale, t } from '../i18n';
import type { LaunchTile } from '../lib/launchTiles';
import { tileImageUrl } from '../lib/media';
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
  if (!option.label && option.save === 'own') return t('launchOptions.own');
  if (!option.label && option.save === 'new') return t('launchOptions.new');
  if (!option.label && option.save === 'shared') return t('launchOptions.shared');
  return option.label ?? t('launchOptions.optionFallback', { n: String(index + 1) });
}

/** "My save 2" for a slot of the player's memory cards. */
export function personalSlotLabel(slot: number): string {
  return t('launchOptions.personalSlot', { n: String(slot) });
}

export function launchTileLabel(tile: LaunchTile): string {
  if (tile.slot !== null) return personalSlotLabel(tile.slot);
  if (tile.signIn && tile.option.personalSave)
    return tile.option.label ?? t('launchOptions.personalSaves');
  return launchOptionLabel(tile.option, tile.optionIndex);
}

/** What becomes of the progress, for an option without a description. */
function saveHint(tile: LaunchTile, signedIn: boolean): string | null {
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

function slotStatus(tile: LaunchTile): string {
  if (!tile.filled) return t('launchOptions.emptySlot');
  const date = tile.savedAt ? new Date(tile.savedAt) : null;
  if (!date || Number.isNaN(date.getTime())) return t('launchOptions.savedSlot');
  return t('launchOptions.savedOn', {
    date: date.toLocaleDateString(locale(), { day: 'numeric', month: 'short', year: 'numeric' }),
  });
}

/**
 * Secondary carousel of a game's launch options, shown over the game
 * carousel when the game has more than one tile (a personal-save option
 * shows one tile per memory-card slot of the signed-in player). Input is
 * routed by `dispatchAction` (left/right, A, B / up); this component only
 * renders.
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
                      {tile.slot ?? i() + 1}
                    </span>
                  }
                >
                  {(src) => <img src={tileImageUrl(src())} alt="" loading="lazy" />}
                </Show>
                <span class={s.tileLabel}>
                  {launchTileLabel(tile)}
                  <Show when={tile.slot !== null || (tile.option.save === 'own' && tile.filled)}>
                    <span class={s.tileMeta}>{slotStatus(tile)}</span>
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
            <Show
              when={
                tile().signIn
                  ? t('launchOptions.signInForSaves')
                  : (tile().option.description ?? saveHint(tile(), props.keepsProgress ?? false))
              }
            >
              {(text) => <p class={s.description}>{text()}</p>}
            </Show>
          )}
        </Show>
      </div>
    </section>
  );
}
