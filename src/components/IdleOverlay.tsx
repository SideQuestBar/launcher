// SPDX-License-Identifier: GPL-3.0-or-later
import { CalendarCheck, Earth, UsersRound } from 'lucide-solid';
import {
  createEffect,
  createMemo,
  createSignal,
  For,
  onCleanup,
  onMount,
  Show,
} from 'solid-js';
import { t, tDynamic } from '../i18n';
import { classifyMedia } from '../lib/media';
import type { Category, Game } from '../types';
import s from './IdleOverlay.module.css';

interface Props {
  games: Game[];
  categories: Category[];
  slideDurationSecs: number;
  startDelaySecs: number;
  bottomLabel: string;
  /**
   * Called when the user dismisses the slideshow via direct overlay click.
   * The id of the game that was being displayed at the moment of dismissal
   * is passed back so the parent can navigate the carousel to that game.
   */
  onDismiss: (currentGameId: string | null) => void;
  /**
   * Called whenever the on-screen slide changes. Lets the parent track the
   * "currently displayed game" so it can apply the same navigate-on-dismiss
   * behaviour when the slideshow is dismissed via an external input
   * (keyboard / controller listener) rather than a direct overlay click.
   */
  onSlideChange?: (gameId: string | null) => void;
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

// Fisher–Yates shuffle, returns a fresh array so we don't mutate the store.
function shuffled<T>(input: readonly T[]): T[] {
  const arr = [...input];
  for (let i = arr.length - 1; i > 0; i--) {
    const j = Math.floor(Math.random() * (i + 1));
    [arr[i], arr[j]] = [arr[j], arr[i]];
  }
  return arr;
}

function imageScreenshots(game: Game): string[] {
  // Screenshots are the only allowed source for the slideshow. We filter out
  // YouTube/video URLs because the slideshow renders everything through a
  // plain <img> tag — video URLs would just produce broken images.
  return game.screenshotUrls.filter((u) => classifyMedia(u).kind === 'image');
}

function pickRandomScreenshot(game: Game): string | null {
  const pool = imageScreenshots(game);
  if (pool.length === 0) return null;
  return pool[Math.floor(Math.random() * pool.length)];
}

function hasScreenshots(game: Game): boolean {
  return imageScreenshots(game).length > 0;
}

interface Slide {
  game: Game;
  image: string | null;
}

export default function IdleOverlay(props: Props) {
  const [order, setOrder] = createSignal<Game[]>([]);
  const [index, setIndex] = createSignal(0);

  const currentSlide = createMemo<Slide | null>(() => {
    const list = order();
    if (list.length === 0) return null;
    const game = list[index() % list.length];
    if (!game) return null;
    return { game, image: pickRandomScreenshot(game) };
  });

  const slideMillis = createMemo(() => {
    const base = Math.max(1, props.slideDurationSecs) * 1000;
    if (index() === 0 && props.startDelaySecs > 0) {
      return base + props.startDelaySecs * 1000;
    }
    return base;
  });

  function buildOrder(prev: Game[]): Game[] {
    // Only games that actually have at least one image screenshot are
    // eligible — the slideshow is screenshots-only, so a game with none
    // would just show the gradient placeholder forever.
    const eligible = props.games.filter(hasScreenshots);
    const next = shuffled(eligible);
    if (
      prev.length > 0 &&
      next.length > 1 &&
      prev[prev.length - 1].id === next[0].id
    ) {
      [next[0], next[1]] = [next[1], next[0]];
    }
    return next;
  }

  function advance() {
    const list = order();
    if (list.length === 0) return;
    const nextIdx = index() + 1;
    if (nextIdx >= list.length) {
      setOrder((prev) => buildOrder(prev));
      setIndex(0);
    } else {
      setIndex(nextIdx);
    }
  }

  let timer: ReturnType<typeof setTimeout> | null = null;

  onMount(() => {
    setOrder(buildOrder([]));
    setIndex(0);
  });

  createEffect(() => {
    const slide = currentSlide();
    if (timer !== null) clearTimeout(timer);
    if (props.onSlideChange) props.onSlideChange(slide?.game.id ?? null);
    if (!slide) return;
    const ms = slideMillis();
    timer = setTimeout(() => advance(), ms);
  });

  onCleanup(() => {
    if (timer !== null) clearTimeout(timer);
  });

  function categoryLabelFor(game: Game): string {
    return (
      props.categories.find((c) => c.id === game.categoryId)?.label ??
      game.categoryId
    );
  }

  function dismiss() {
    const slide = currentSlide();
    props.onDismiss(slide?.game.id ?? null);
  }

  return (
    <button
      type="button"
      class={s.overlay}
      aria-label={t('idle.dismissAria')}
      onClick={dismiss}
      onKeyDown={dismiss}
    >
      <Show
        when={currentSlide()}
        fallback={
          <div class={s.empty}>
            <span class={s.emptyText}>{t('idle.noGames')}</span>
          </div>
        }
        keyed
      >
        {(slide) => {
          // `keyed` Show: this block re-runs every time the slide changes,
          // remounting the slide div so the Ken Burns + content-rise CSS
          // animations restart cleanly on each slide. We capture all
          // derived values up-front so the slide stays stable.
          const { game, image } = slide;
          const c = resolveCountry(game.country);
          const publisher = game.publisher;
          const credit = publisher
            ? t('game.developedByPublished', {
                developer: game.developer,
                publisher,
              })
            : t('game.developedBy', { developer: game.developer });
          return (
            <div class={s.slide}>
              <Show when={image} fallback={<div class={s.bgFallback} />}>
                {(u) => (
                  <img class={s.bg} src={u()} alt="" aria-hidden="true" />
                )}
              </Show>
              <div class={s.scrim} aria-hidden="true" />

              <div class={s.content}>
                <div class={s.category}>{categoryLabelFor(game)}</div>

                <Show
                  when={game.logoUrl}
                  fallback={<h1 class={s.title}>{game.title}</h1>}
                >
                  {(logo) => (
                    <img class={s.logo} src={logo()} alt={game.title} />
                  )}
                </Show>

                <div class={s.credit}>{credit}</div>

                <div class={s.metaLine}>
                  <span class={s.metaChunk}>
                    <CalendarCheck size={18} />
                    {game.releaseDate}
                  </span>
                  <span class={s.metaChunk}>
                    <Earth size={18} />
                    {c.flag ? `${c.name} ${c.flag}` : c.name}
                  </span>
                  <span class={s.metaChunk}>
                    <UsersRound size={18} />
                    {game.players}
                  </span>
                </div>

                <Show when={(game.tags?.length ?? 0) > 0}>
                  <div class={s.tagList}>
                    <For each={game.tags}>
                      {(tag) => <span class={s.tag}>{tag}</span>}
                    </For>
                  </div>
                </Show>

                <Show when={game.description.length > 0}>
                  <p class={s.description}>{game.description[0]}</p>
                </Show>
              </div>
            </div>
          );
        }}
      </Show>

      <Show when={props.bottomLabel.trim().length > 0}>
        <div class={s.bottomLabel} aria-live="polite">
          {props.bottomLabel}
        </div>
      </Show>
    </button>
  );
}
