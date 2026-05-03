// SPDX-License-Identifier: GPL-3.0-or-later
// Thin compatibility shim - see `src/lib/eventBus.ts` for the actual impl.
import { dispatch, type PanelAction } from './lib/eventBus';

export type { PanelAction };

export function dispatchPanelInput(action: PanelAction): void {
  dispatch('panel_input', action);
}
