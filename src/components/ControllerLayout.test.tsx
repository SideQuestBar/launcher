// SPDX-License-Identifier: GPL-3.0-or-later
// ControllerLayout - a game's button mapping around a controller graphic,
// shown first in the in-game menu.

import { render } from '@solidjs/testing-library';
import { describe, expect, it } from 'vitest';
import { t } from '../i18n';
import { makeGame } from '../test-utils';
import ControllerLayout, { hasControllerLayout } from './ControllerLayout';

describe('ControllerLayout', () => {
  it('lists each bound control with its glyph, split by hand', () => {
    const { getByAltText, getByLabelText, container } = render(() => (
      <ControllerLayout layout={{ a: 'Jump', leftStick: 'Move', lt: 'Aim', menu: 'Pause' }} />
    ));
    expect(getByLabelText(t('help.controls'))).toBeInTheDocument();
    expect(getByAltText('A')).toBeInTheDocument();
    expect(getByAltText(t('controllerLayout.leftStick'))).toBeInTheDocument();

    const [left, right] = container.querySelectorAll('ul');
    expect(left.textContent).toBe('AimMove');
    expect(right.textContent).toBe('JumpPause');
  });

  it('skips unbound controls', () => {
    const { queryByAltText } = render(() => <ControllerLayout layout={{ b: 'Dash' }} />);
    expect(queryByAltText('A')).toBeNull();
    expect(queryByAltText('B')).toBeInTheDocument();
  });

  it('shows where every PlayStation button is, with what it does where the game says so', () => {
    const { container, getAllByRole } = render(() => (
      <ControllerLayout layout={{ a: 'Ollie', leftStick: 'Move' }} playstation />
    ));
    const rows = (side: Element) =>
      [...side.querySelectorAll('li')].map((li) =>
        [
          li.querySelector('img')?.alt,
          li.querySelector('svg')?.getAttribute('aria-label'),
          li.textContent,
        ].filter(Boolean),
      );
    const [left, right] = container.querySelectorAll('ul');
    expect(rows(left)).toEqual([
      ['LT', 'L2'],
      ['LB', 'L1'],
      [t('controllerLayout.leftStick'), 'Move'],
      [t('controllerLayout.leftStickPress'), 'L3'],
      [t('controllerLayout.view'), 'SELECT'],
    ]);
    expect(rows(right)).toEqual([
      ['RT', 'R2'],
      ['RB', 'R1'],
      ['Y', t('playing.triangle'), t('playing.triangle')],
      ['X', t('playing.square'), t('playing.square')],
      ['B', t('playing.circle'), t('playing.circle')],
      ['A', t('playing.cross'), 'Ollie'],
      [t('controllerLayout.rightStickPress'), 'R3'],
      [t('controllerLayout.menu'), 'START'],
    ]);
    expect(getAllByRole('img').length).toBeGreaterThan(4);
  });

  it('hasControllerLayout is false for an empty or missing layout', () => {
    expect(hasControllerLayout(makeGame())).toBe(false);
    expect(hasControllerLayout(null)).toBe(false);
    expect(hasControllerLayout(makeGame({ controllerLayout: { x: 'Grab' } }))).toBe(true);
  });
});
