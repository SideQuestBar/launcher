// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-30 - ExitGameDialog. The variants share one layout: the `exit`
// and `restart` confirmations (no countdown) and the `idle` "Still there?" prompt (with an
// armed auto-close countdown). Verifies button wiring, focus highlighting, the
// countdown tick, and the onAutoClose-vs-onClose distinction.

import { fireEvent, render } from '@solidjs/testing-library';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { t } from '../i18n';
import ExitGameDialog from './ExitGameDialog';

afterEach(() => vi.useRealTimers());

describe('ExitGameDialog - exit variant', () => {
  it('renders the exit heading and both buttons, no countdown', () => {
    const { getByText, getByRole, queryByText } = render(() => (
      <ExitGameDialog
        gameTitle="Celeste"
        focusIndex={1}
        variant="exit"
        cancelLabel="Cancel"
        onClose={() => {}}
        onCancel={() => {}}
      />
    ));
    expect(getByText(t('playing.exitTitle'))).toBeInTheDocument();
    expect(getByRole('button', { name: t('game.closeGameButton') })).toBeInTheDocument();
    expect(getByRole('button', { name: 'Cancel' })).toBeInTheDocument();
    expect(queryByText(/Auto closing in/)).toBeNull();
  });

  it('wires the close and cancel buttons to their callbacks', () => {
    const onClose = vi.fn();
    const onCancel = vi.fn();
    const { getByRole } = render(() => (
      <ExitGameDialog
        gameTitle="Celeste"
        focusIndex={0}
        variant="exit"
        cancelLabel="Cancel"
        onClose={onClose}
        onCancel={onCancel}
      />
    ));
    fireEvent.click(getByRole('button', { name: t('game.closeGameButton') }));
    fireEvent.click(getByRole('button', { name: 'Cancel' }));
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(onCancel).toHaveBeenCalledTimes(1);
  });

  it('highlights the focused button via focusIndex', () => {
    const { getByRole } = render(() => (
      <ExitGameDialog
        gameTitle="Celeste"
        focusIndex={0}
        variant="exit"
        cancelLabel="Cancel"
        onClose={() => {}}
        onCancel={() => {}}
      />
    ));
    expect(getByRole('button', { name: t('game.closeGameButton') }).className).toMatch(
      /optionFocused/,
    );
    expect(getByRole('button', { name: 'Cancel' }).className).not.toMatch(/optionFocused/);
  });
});

describe('ExitGameDialog - restart variant', () => {
  it('asks about restarting and wires its button', () => {
    const onClose = vi.fn();
    const { getByText, getByRole, queryByRole } = render(() => (
      <ExitGameDialog
        gameTitle="Celeste"
        focusIndex={1}
        variant="restart"
        cancelLabel="Cancel"
        onClose={onClose}
        onCancel={() => {}}
      />
    ));
    expect(getByText(t('playing.restartTitle'))).toBeInTheDocument();
    expect(getByText(t('game.unsavedWarning'))).toBeInTheDocument();
    expect(queryByRole('button', { name: t('game.closeGameButton') })).toBeNull();
    fireEvent.click(getByRole('button', { name: t('playing.restartGame') }));
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});

describe('ExitGameDialog - idle variant', () => {
  it('shows the still-there heading and a live countdown when armed', () => {
    const { getByText } = render(() => (
      <ExitGameDialog
        gameTitle="Celeste"
        focusIndex={1}
        variant="idle"
        countdownSecs={120}
        countdownActive={true}
        cancelLabel="Return to game"
        onClose={() => {}}
        onCancel={() => {}}
      />
    ));
    expect(getByText(t('idle.stillThere'))).toBeInTheDocument();
    expect(getByText(t('idle.autoClosingIn', { secs: '120' }))).toBeInTheDocument();
  });

  it('counts down and fires onAutoClose (not onClose) at zero', () => {
    vi.useFakeTimers();
    const onClose = vi.fn();
    const onAutoClose = vi.fn();
    const { getByText } = render(() => (
      <ExitGameDialog
        gameTitle="Celeste"
        focusIndex={1}
        variant="idle"
        countdownSecs={2}
        countdownActive={true}
        cancelLabel="Return to game"
        onClose={onClose}
        onCancel={() => {}}
        onAutoClose={onAutoClose}
      />
    ));

    vi.advanceTimersByTime(1_000);
    expect(getByText(t('idle.autoClosingIn', { secs: '1' }))).toBeInTheDocument();

    vi.advanceTimersByTime(1_100); // cross zero
    expect(onAutoClose).toHaveBeenCalledTimes(1);
    expect(onClose).not.toHaveBeenCalled();
  });

  // An NTP correction on a cabinet that booted with a wrong clock must not
  // be mistaken for the player having walked away.
  it('does not auto-close when the wall clock jumps forward', () => {
    vi.useFakeTimers();
    const onAutoClose = vi.fn();
    render(() => (
      <ExitGameDialog
        gameTitle="Celeste"
        focusIndex={1}
        variant="idle"
        countdownSecs={120}
        countdownActive={true}
        cancelLabel="Return to game"
        onClose={() => {}}
        onCancel={() => {}}
        onAutoClose={onAutoClose}
      />
    ));

    vi.advanceTimersByTime(1_000);
    vi.setSystemTime(Date.now() + 3_600_000);
    vi.advanceTimersByTime(1_000);

    expect(onAutoClose).not.toHaveBeenCalled();
  });

  it('omits the countdown line when the timer is paused', () => {
    const { queryByText } = render(() => (
      <ExitGameDialog
        gameTitle="Celeste"
        focusIndex={1}
        variant="idle"
        countdownSecs={120}
        countdownActive={false}
        cancelLabel="Return to game"
        onClose={() => {}}
        onCancel={() => {}}
      />
    ));
    expect(queryByText(/Auto closing in/)).toBeNull();
  });
});
