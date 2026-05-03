export type PanelAction = 'scroll_up' | 'scroll_down';

export function dispatchPanelInput(action: PanelAction) {
  window.dispatchEvent(new CustomEvent('panel_input', { detail: { action } }));
}
