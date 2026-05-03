// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-24 - ControlHint badge rendering. Accepts a single control or an
// array; renders one glyph per control plus an optional trailing label.

import { render } from '@solidjs/testing-library';
import { describe, expect, it } from 'vitest';
import ControlHint from './ControlHint';

describe('ControlHint', () => {
  it('renders a single button glyph with its alt text', () => {
    const { container, getByAltText } = render(() => <ControlHint controls="a" />);
    expect(container.querySelectorAll('img')).toHaveLength(1);
    expect(getByAltText('A')).toBeInTheDocument();
  });

  it('renders one glyph per control in an array', () => {
    const { container, getByAltText } = render(() => <ControlHint controls={['lb', 'rb']} />);
    expect(container.querySelectorAll('img')).toHaveLength(2);
    expect(getByAltText('LB')).toBeInTheDocument();
    expect(getByAltText('RB')).toBeInTheDocument();
  });

  it('renders the trailing label when provided', () => {
    const { getByText } = render(() => <ControlHint controls="b" label="Close" />);
    expect(getByText('Close')).toBeInTheDocument();
  });

  it('omits the label element when no label is given', () => {
    const { container } = render(() => <ControlHint controls="b" />);
    // Only the badge wrapper(s) - no trailing text node.
    expect(container.textContent?.trim()).toBe('');
  });
});
