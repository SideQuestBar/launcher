// SPDX-License-Identifier: GPL-3.0-or-later
import { QrCode } from '@ark-ui/solid/qr-code';
import { CalendarCheck, Clock, Earth, Save, Star, UsersRound } from 'lucide-solid';
import { createEffect, createMemo, For, on, onCleanup, onMount, Show } from 'solid-js';
import { t } from '../i18n';
import { formatCountries } from '../lib/country';
import { subscribe } from '../lib/eventBus';
import { savedText } from '../lib/progress';
import { fitsQrCode } from '../lib/qrLink';
import { registerPanelScroller } from '../panelEvents';
import { useLauncherStore } from '../store';
import s from './CenterPanel.module.css';
import LeaderboardPanel from './LeaderboardPanel';

function formatPlaytime(seconds: number): string | null {
  if (seconds <= 0) return null;
  if (seconds < 60) return t('game.playtimeMinutesShort');
  if (seconds < 3600) {
    const minutes = Math.floor(seconds / 60);
    return t('game.playtimeMinutes', { minutes: String(minutes) });
  }
  const hours = Math.floor(seconds / 3600);
  const minutes = Math.floor((seconds % 3600) / 60);
  return t('game.playtimeHoursMinutes', {
    hours: String(hours),
    minutes: String(minutes),
  });
}

// Pixels scrolled per up/down nav tick. Kept small so a single press
// nudges the description by a line or two - the previous 160px jumped
// roughly half the visible area at typical font sizes, which felt
// like a page-down on every tap.
const SCROLL_STEP = 64;

export default function CenterPanel() {
  const [state, actions] = useLauncherStore();
  const currentGame = actions.currentGame;
  let scrollRef: HTMLDivElement | undefined;
  // Whether the description left the top. Assigning `scrollTop` makes the
  // engine lay the page out on the spot, so it is only done when needed
  // instead of on every step through the carousel.
  let scrolled = false;
  const setScrollRef = (el: HTMLDivElement) => {
    scrollRef = el;
    scrolled = false;
    el.addEventListener('scroll', () => (scrolled = true), { passive: true });
    registerPanelScroller(el);
  };
  onCleanup(() => registerPanelScroller(null));

  // A game with a single way to start it here (a tab with only its challenge)
  // starts without the picker, which would have described it.
  const onlyOption = createMemo(() => {
    const tiles = actions.currentLaunchTiles();
    const option = tiles.length === 1 ? tiles[0].option : null;
    return option?.description && !option.personalSave ? option : null;
  });

  // The signed-in player's save of this game.
  const save = createMemo(() =>
    state.player.info ? state.player.saves.find((each) => each.game === currentGame()?.id) : null,
  );

  // Each game's description starts at the top: down scrolls it before
  // moving on to the launch options, so a scroll position left over from
  // the previous game would skip straight past the text.
  createEffect(
    on(
      () => [currentGame()?.id, onlyOption()?.description],
      () => {
        if (!scrollRef || !scrolled) return;
        scrollRef.scrollTop = 0;
        scrolled = false;
      },
    ),
  );

  onMount(() => {
    const unsubscribe = subscribe('panel_input', (action) => {
      if (!scrollRef) return;
      if (action === 'scroll_up') scrollRef.scrollBy({ top: -SCROLL_STEP, behavior: 'smooth' });
      else if (action === 'scroll_down')
        scrollRef.scrollBy({ top: SCROLL_STEP, behavior: 'smooth' });
    });
    onCleanup(unsubscribe);
  });

  const playtimeLabel = createMemo(() => {
    if (!state.uiConfig.enablePlaytimeTracking) return null;
    const game = currentGame();
    if (!game) return null;
    const secs = state.playtimes[game.id] ?? 0;
    return formatPlaytime(secs);
  });

  return (
    <main class={s.centerPanel}>
      <Show when={currentGame()}>
        {(game) => (
          <div class={s.panelRow}>
            <div class={s.panelLeft}>
              <Show when={game().logoUrl} fallback={<div class={s.gameTitle}>{game().title}</div>}>
                <div class={s.logoWrap}>
                  <img class={s.logo} src={game().logoUrl ?? undefined} alt={game().title} />
                </div>
              </Show>

              <div class={s.devCredit}>
                {(() => {
                  const publisher = game().publisher;
                  return publisher
                    ? t('game.developedByPublished', {
                        developer: game().developer,
                        publisher,
                      })
                    : t('game.developedBy', { developer: game().developer });
                })()}
              </div>

              <div class={s.metaLine}>
                <span class={s.metaChunk}>
                  <CalendarCheck size={14} />
                  {game().releaseDate}
                </span>
                <Show when={formatCountries(game().country)}>
                  {(countries) => (
                    <span class={s.metaChunk}>
                      <Earth size={14} />
                      {countries()}
                    </span>
                  )}
                </Show>
                <span class={s.metaChunk}>
                  <UsersRound size={14} />
                  {game().players}
                </span>
                <Show when={playtimeLabel()}>
                  {(label) => (
                    <span class={s.metaChunk}>
                      <Clock size={14} />
                      {label()}
                    </span>
                  )}
                </Show>
                <Show
                  when={game().savedProgress && state.player.enabled && state.player.personalSaves}
                >
                  <span class={s.metaChunk} data-testid="saved-progress">
                    <Save size={14} />
                    <Show when={save()} fallback={t('game.savedProgress')}>
                      {(mine) => savedText(mine().updatedAt)}
                    </Show>
                  </span>
                </Show>
                <Show when={state.player.info && state.player.favorites.includes(game().id)}>
                  <span class={`${s.metaChunk} ${s.favorite}`} data-testid="favorite-marker">
                    <Star size={14} fill="currentColor" />
                    {t('player.favorite')}
                  </span>
                </Show>
              </div>

              <Show when={(game().tags?.length ?? 0) > 0}>
                <div class={s.tagList}>
                  <For each={game().tags}>{(tag) => <span class={s.tag}>{tag}</span>}</For>
                </div>
              </Show>

              <Show when={game().description.length > 0 || onlyOption()}>
                <div ref={setScrollRef} class={s.scrollContent}>
                  <Show when={onlyOption()}>
                    {(option) => (
                      <section class={s.onlyOption} data-testid="only-option">
                        <Show when={option().label}>{(label) => <h2>{label()}</h2>}</Show>
                        <p>{option().description}</p>
                      </section>
                    )}
                  </Show>
                  <For each={game().description}>{(para) => <p>{para}</p>}</For>
                </div>
              </Show>
            </div>

            <div class={s.panelRight}>
              <LeaderboardPanel />
              <Show when={fitsQrCode(game().qrUrl ?? '') && game().qrUrl}>
                {(qrUrl) => (
                  <div class={s.qrSection}>
                    <QrCode.Root value={qrUrl()} class={s.qrCode}>
                      <QrCode.Frame>
                        <QrCode.Pattern />
                      </QrCode.Frame>
                    </QrCode.Root>
                    <Show when={game().qrLabel}>
                      {(label) => <span class={s.qrLabel}>{label()}</span>}
                    </Show>
                  </div>
                )}
              </Show>
            </div>
          </div>
        )}
      </Show>
    </main>
  );
}
