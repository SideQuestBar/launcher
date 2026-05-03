// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-21 - LoadingScreen smoke render.

import { render } from '@solidjs/testing-library';
import { describe, expect, it } from 'vitest';
import { t } from '../i18n';
import LoadingScreen from './LoadingScreen';

describe('LoadingScreen', () => {
  it('renders the localised loading title and a spinner', () => {
    const { container, getByText } = render(() => <LoadingScreen />);
    expect(getByText(t('loading.title'))).toBeInTheDocument();
    // Title + spinner are the two children of the root.
    expect(container.firstChild?.childNodes).toHaveLength(2);
  });
});
