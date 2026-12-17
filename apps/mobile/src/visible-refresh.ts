/**
 * Refreshes a screen's data while it shows and the app is in the foreground: once at the start, on each return to the
 * foreground, and every `everyMs` in between. Nothing runs in the background. No React Native, so vitest runs it.
 */

/** How often Computers reads the list again while it shows. */
export const COMPUTERS_REFRESH_MS = 30_000;

/** The part of React Native's `AppState` this needs. */
export type AppStateSource = {
  currentState: string | null | undefined;
  addEventListener(type: "change", listener: (state: string) => void): { remove(): void };
};

/**
 * Starts refreshing. `every`: also on a timer while the app is active; without it, only at the start and on each return
 * to the foreground. Returns the stop, for the screen's blur.
 */
export function refreshWhileVisible(refresh: () => void, appState: AppStateSource, every?: number): () => void {
  let timer: ReturnType<typeof setInterval> | undefined;
  const start = () => {
    if (every && timer === undefined) timer = setInterval(refresh, every);
  };
  const stop = () => {
    clearInterval(timer);
    timer = undefined;
  };
  refresh();
  if (appState.currentState === "active") start();
  const subscription = appState.addEventListener("change", (state) => {
    if (state !== "active") return stop();
    refresh();
    start();
  });
  return () => {
    stop();
    subscription.remove();
  };
}
