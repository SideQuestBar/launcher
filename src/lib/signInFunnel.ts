// SPDX-License-Identifier: GPL-3.0-or-later
/**
 * The steps of signing in on the station, for the usage counters (`usage.ts`):
 * how many open the panel, get to see a code, and finish, leave or play as a
 * guest. One opening of the panel counts each step once, however often its
 * code was renewed. Nothing here knows who signs in.
 */
import { countUsage, type UsageDims } from './usage';

type Step = UsageDims['signin'];

export function createSignInFunnel(count: (step: Step) => void) {
  let open = false;
  let done = false;
  const seen = new Set<Step>();
  const once = (step: Step) => {
    if (!open || seen.has(step)) return;
    seen.add(step);
    count(step);
  };
  const finish = (step: Step) => {
    if (!open || done) return;
    done = true;
    count(step);
  };
  return {
    /** The sign-in is on screen. `forLaunch`: because a launch asked for a player. */
    opened(forLaunch: boolean): void {
      open = true;
      done = false;
      seen.clear();
      count(forLaunch ? 'opened_for_launch' : 'opened');
    },
    codeShown: () => once('code_shown'),
    unreachable: () => once('unreachable'),
    /** Refused on the phone; a new code follows. */
    declined: () => once('declined'),
    /** The code ran out before anybody used it; a new one follows. */
    expired: () => once('expired'),
    approved: () => finish('approved'),
    /** Played without signing in, where the launch allowed it. */
    guest: () => finish('guest'),
    /** The sign-in left the screen: `closed` unless it ended another way. */
    closed(): void {
      if (!open) return;
      if (!done) count('closed');
      open = false;
    },
  };
}

/** The one sign-in panel there is. */
export const signInFunnel = createSignInFunnel((step) => countUsage('signin', step));
