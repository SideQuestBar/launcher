// SPDX-License-Identifier: GPL-3.0-or-later
import { QrCode } from '@ark-ui/solid/qr-code';
import { CalendarCheck, Clock, Earth, UsersRound } from 'lucide-solid';
import { createMemo, For, onCleanup, onMount, Show } from 'solid-js';
import { t, tDynamic } from '../i18n';
import { subscribe } from '../lib/eventBus';
import { useLauncherStore } from '../store';
import s from './CenterPanel.module.css';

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

const SUBDIVISION_FLAGS: Record<string, string> = {
  ENG: '\u{1F3F4}\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}',
  SCT: '\u{1F3F4}\u{E0067}\u{E0062}\u{E0073}\u{E0063}\u{E0074}\u{E007F}',
  WAL: '\u{1F3F4}\u{E0067}\u{E0062}\u{E0077}\u{E006C}\u{E0073}\u{E007F}',
};

function codeToFlag(code: string): string {
  return [...code.toUpperCase()]
    .map((c) => String.fromCodePoint(0x1f1e6 - 65 + c.charCodeAt(0)))
    .join('');
}

function resolveCountry(value: string): { name: string; flag: string } {
  const upper = value.trim().toUpperCase();
  const name = tDynamic(`countries.${upper}`);
  if (!name) return { name: value, flag: '' };
  if (SUBDIVISION_FLAGS[upper]) return { name, flag: SUBDIVISION_FLAGS[upper] };
  if (upper.length === 2) return { name, flag: codeToFlag(upper) };
  return { name, flag: '' };
}

// Pixels scrolled per up/down nav tick. Kept small so a single press
// nudges the description by a line or two — the previous 160px jumped
// roughly half the visible area at typical font sizes, which felt
// like a page-down on every tap.
const SCROLL_STEP = 64;

export default function CenterPanel() {
  const [state] = useLauncherStore();
  let scrollRef: HTMLDivElement | undefined;

  onMount(() => {
    const unsubscribe = subscribe('panel_input', (action) => {
      if (!scrollRef) return;
      if (action === 'scroll_up') scrollRef.scrollBy({ top: -SCROLL_STEP, behavior: 'smooth' });
      else if (action === 'scroll_down')
        scrollRef.scrollBy({ top: SCROLL_STEP, behavior: 'smooth' });
    });
    onCleanup(unsubscribe);
  });

  const filteredGames = createMemo(() => {
    if (state.onlyGameId !== null) return state.games.filter((g) => g.id === state.onlyGameId);
    return state.games.filter((g) => g.categoryId === state.selectedCategoryId);
  });

  const currentGame = createMemo(() => filteredGames()[state.selectedGameIndex]);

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
              <div class={s.panelBg} />

              {/* Logo if available, otherwise title text */}
              <Show when={game().logoUrl} fallback={<div class={s.gameTitle}>{game().title}</div>}>
                <div class={s.logoWrap}>
                  <img class={s.logo} src={game().logoUrl} alt={game().title} />
                </div>
              </Show>

              {/* Date · Country · Players */}
              <div class={s.metaLine}>
                <span class={s.metaChunk}>
                  <CalendarCheck size={14} />
                  {game().releaseDate}
                </span>
                <span class={s.metaChunk}>
                  <Earth size={14} />
                  {(() => {
                    const c = resolveCountry(game().country);
                    return c.flag ? `${c.name} ${c.flag}` : c.name;
                  })()}
                </span>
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
              </div>

              {/* Tag badges */}
              <Show when={(game().tags?.length ?? 0) > 0}>
                <div class={s.tagList}>
                  <For each={game().tags}>{(tag) => <span class={s.tag}>{tag}</span>}</For>
                </div>
              </Show>

              {/* Scrollable description */}
              <Show when={game().description.length > 0}>
                <div ref={scrollRef} class={s.scrollContent}>
                  <For each={game().description}>{(para) => <p>{para}</p>}</For>
                </div>
              </Show>

              {/* Developer / publisher credit */}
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
            </div>

            <Show when={game().qrUrl}>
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
        )}
      </Show>
    </main>
  );
}
