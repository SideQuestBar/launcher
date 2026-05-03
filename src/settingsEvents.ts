// SPDX-License-Identifier: GPL-3.0-or-later
type Handler = (action: string) => void;

let activeHandler: Handler | null = null;

export function registerSettingsInputHandler(handler: Handler): () => void {
  activeHandler = handler;
  return () => {
    // Only clear if we're still the live registration. SolidJS can mount a
    // replacement SettingsMenu before the outgoing one's onCleanup runs; an
    // unconditional `= null` would then deafen the new menu until remount.
    if (activeHandler === handler) activeHandler = null;
  };
}

export function dispatchSettingsInput(action: string): void {
  activeHandler?.(action);
}

export type SettingsInitialSubView = 'help' | 'preferences';

// One-shot hint consumed by SettingsMenu on mount: lets the App.tsx dispatcher
// jump straight into a subview (currently only 'help', wired to the Y-button
// shortcut). The value is cleared on consume so a subsequent open of the
// menu - e.g. via Start - lands on the main list as usual.
let pendingInitialSubView: SettingsInitialSubView | null = null;

export function setSettingsInitialSubView(subView: SettingsInitialSubView | null): void {
  pendingInitialSubView = subView;
}

export function consumeSettingsInitialSubView(): SettingsInitialSubView | null {
  const v = pendingInitialSubView;
  pendingInitialSubView = null;
  return v;
}
