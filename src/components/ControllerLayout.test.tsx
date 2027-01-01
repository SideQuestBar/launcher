// SPDX-License-Identifier: GPL-3.0-or-later
// ControllerLayout - a game's button mapping around a drawing of the controller,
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
    expect(right.textContent).toBe('PauseJump');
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
      [t('controllerLayout.view'), 'SELECT'],
      [t('controllerLayout.leftStick'), 'Move'],
      [t('controllerLayout.leftStickPress'), 'L3'],
    ]);
    expect(rows(right)).toEqual([
      ['RT', 'R2'],
      ['RB', 'R1'],
      [t('controllerLayout.menu'), 'START'],
      ['Y', t('playing.triangle'), t('playing.triangle')],
      ['B', t('playing.circle'), t('playing.circle')],
      ['A', t('playing.cross'), 'Ollie'],
      ['X', t('playing.square'), t('playing.square')],
      [t('controllerLayout.rightStickPress'), 'R3'],
    ]);
    expect(getAllByRole('img').length).toBeGreaterThan(4);
  });

  it('draws a line from every control in use to its row, and none for the others', () => {
    const { container, getByLabelText } = render(() => (
      <ControllerLayout layout={{ a: 'Jump', dpadUp: 'Map', menu: 'Pause' }} />
    ));
    expect(getByLabelText(t('controllerLayout.controllerAlt'))).toBeInTheDocument();
    const lines = [...container.querySelectorAll('[data-leader]')];
    expect(lines.map((line) => line.getAttribute('data-leader'))).toEqual(['dpadUp', 'menu', 'a']);
  });

  it('keeps the words of an action as the game wrote them', () => {
    const label = 'Look behind / car missions / horn';
    const { container } = render(() => <ControllerLayout layout={{ a: label }} />);
    expect(container.querySelector('li')?.textContent).toBe(label);
  });

  it('hasControllerLayout is false for an empty or missing layout', () => {
    expect(hasControllerLayout(makeGame())).toBe(false);
    expect(hasControllerLayout(null)).toBe(false);
    expect(hasControllerLayout(makeGame({ controllerLayout: { x: 'Grab' } }))).toBe(true);
  });
});
