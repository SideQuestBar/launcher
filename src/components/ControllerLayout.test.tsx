// SPDX-License-Identifier: GPL-3.0-or-later
// ControllerLayout - a game's button mapping around a controller graphic,
// shown in the in-game Help.

import { render } from '@solidjs/testing-library';
import { describe, expect, it } from 'vitest';
import { t } from '../i18n';
import { makeGame } from '../test-utils';
import ControllerLayout, { hasControllerLayout } from './ControllerLayout';

describe('ControllerLayout', () => {
  it('lists each bound control with its glyph, split by hand', () => {
    const { getByAltText, getByText, container } = render(() => (
      <ControllerLayout layout={{ a: 'Jump', leftStick: 'Move', lt: 'Aim', menu: 'Pause' }} />
    ));
    expect(getByText(t('help.controls'))).toBeInTheDocument();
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

  it('hasControllerLayout is false for an empty or missing layout', () => {
    expect(hasControllerLayout(makeGame())).toBe(false);
    expect(hasControllerLayout(null)).toBe(false);
    expect(hasControllerLayout(makeGame({ controllerLayout: { x: 'Grab' } }))).toBe(true);
  });
});
