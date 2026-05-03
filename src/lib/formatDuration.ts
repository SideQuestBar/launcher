// SPDX-License-Identifier: GPL-3.0-or-later
/**
 * Plain "Xh Ym" / "Ym" / "<1m" duration string. Used for the in-game menu's
 * Total and This-session lines (which wrap this with their own label).
 *
 * Pulled out of `PlayingView.tsx` so the bucketing/formatting rules are
 * independently testable. The output strings are sourced from the i18n
 * dictionary (`playing.duration*`) so all three locales render correctly.
 *
 * Negative inputs are clamped to zero so a transient clock skew can't yield
 * a confusing "-3m" string in the playtime UI.
 */
import { t } from '../i18n';

export function formatDuration(seconds: number): string {
  const safeSeconds = Number.isFinite(seconds) && seconds > 0 ? seconds : 0;
  if (safeSeconds < 60) return t('playing.durationLessThanMin');
  if (safeSeconds < 3600) {
    const minutes = Math.floor(safeSeconds / 60);
    return t('playing.durationMinutes', { minutes: String(minutes) });
  }
  const hours = Math.floor(safeSeconds / 3600);
  const minutes = Math.floor((safeSeconds % 3600) / 60);
  return minutes > 0
    ? t('playing.durationHoursMinutes', { hours: String(hours), minutes: String(minutes) })
    : t('playing.durationHours', { hours: String(hours) });
}
