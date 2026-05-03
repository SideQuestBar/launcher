// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-22 - LockOverlay smoke render. The overlay is a styling-only blackout
// element, so the only contract is that it renders a single element.

import { render } from '@solidjs/testing-library';
import { describe, expect, it } from 'vitest';
import LockOverlay from './LockOverlay';

describe('LockOverlay', () => {
  it('renders a single overlay element', () => {
    const { container } = render(() => <LockOverlay />);
    expect(container.firstChild).toBeInstanceOf(HTMLDivElement);
    expect(container.childNodes).toHaveLength(1);
  });
});
