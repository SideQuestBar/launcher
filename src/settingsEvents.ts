type Handler = (action: string) => void;

let activeHandler: Handler | null = null;

export function registerSettingsInputHandler(handler: Handler): () => void {
  activeHandler = handler;
  return () => {
    activeHandler = null;
  };
}

export function dispatchSettingsInput(action: string): void {
  activeHandler?.(action);
}
