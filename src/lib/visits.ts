// SPDX-License-Identifier: GPL-3.0-or-later
/**
 * Visits, for the usage counters (`usage.ts`): from the first input after the
 * slideshow (or after the launcher started) until the slideshow comes back.
 * Counted is that there was one, which kinds of input it used, whether a game
 * was played and how long the menus were on screen. Not who it was: a visit
 * has no identity, and two people after each other are one visit.
 *
 * Pure: the clock and the counting are handed in.
 */
import type { UsageDims } from './usage';

export type InputKind = UsageDims['input_used'];

/** Where the tracker counts (`countUsage` in the launcher, a list in tests). */
export interface VisitCounts {
  visit(): void;
  visitEnd(outcome: UsageDims['visit_end']): void;
  inputUsed(kind: InputKind): void;
  browsed(seconds: number): void;
}

/** Longer in the menus without a break is a station left on, not somebody browsing. */
const MAX_BROWSE_SECS = 3600;

export function createVisitTracker(counts: VisitCounts) {
  let visiting = false;
  let played = false;
  const inputs = new Set<InputKind>();
  /** Since when the menus are on screen in this visit; null during a game. */
  let menuSince: number | null = null;

  function browsedUntil(now: number) {
    if (menuSince === null) return;
    const secs = Math.round((now - menuSince) / 1000);
    menuSince = null;
    if (secs >= 1) counts.browsed(Math.min(secs, MAX_BROWSE_SECS));
  }

  return {
    /** Any input the launcher got, at `now` (a monotonic clock, ms). */
    input(kind: InputKind, now: number): void {
      if (!visiting) {
        visiting = true;
        played = false;
        inputs.clear();
        menuSince = now;
        counts.visit();
      }
      if (!inputs.has(kind)) {
        inputs.add(kind);
        counts.inputUsed(kind);
      }
    },
    /** A game is starting. */
    gameStarted(now: number): void {
      if (!visiting) return;
      played = true;
      browsedUntil(now);
    },
    /** The game is over: the menus are back. */
    gameEnded(now: number): void {
      if (visiting) menuSince = now;
    },
    /**
     * The slideshow started: whoever was here left when they last gave input
     * (`lastInputAt`), not when the slideshow gave up waiting.
     */
    slideshowStarted(lastInputAt: number): void {
      if (!visiting) return;
      if (menuSince !== null) browsedUntil(Math.max(lastInputAt, menuSince));
      counts.visitEnd(played ? 'played' : 'left');
      visiting = false;
    },
  };
}

export type VisitTracker = ReturnType<typeof createVisitTracker>;
