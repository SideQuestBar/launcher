export type MediaAction = 'play_pause';

export function dispatchMediaInput(action: MediaAction) {
  window.dispatchEvent(new CustomEvent('media_input', { detail: { action } }));
}
