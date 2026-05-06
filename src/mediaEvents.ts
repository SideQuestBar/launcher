// Thin compatibility shim — see `src/lib/eventBus.ts` for the actual impl.
import { dispatch, type MediaAction } from './lib/eventBus';

export type { MediaAction };

export function dispatchMediaInput(action: MediaAction): void {
  dispatch('media_input', action);
}
