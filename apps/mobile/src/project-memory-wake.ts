/** How often an open Memory view pulls while the app is in the foreground. */
export const MEMORY_POLL_MS = 60_000;

/** What wakes an open Memory view's sync: the app coming to the foreground, and the network coming back. */
export interface WakeSources {
  onForeground(wake: () => void): () => void;
  onNetwork(wake: () => void): () => void;
  /** Whether the app is in the foreground now. */
  active(): boolean;
}

/**
 * Runs `sync` now, when the app comes to the foreground, when the network returns, and every `MEMORY_POLL_MS` while the
 * app is in the foreground, so a note deleted elsewhere leaves an open view within a minute. Each run is the serialized
 * sync (`startSync`): a tick while one runs queues behind it. The answer stops all of it.
 */
export function wakeSync(sync: () => void, sources: WakeSources): () => void {
  sync();
  const timer = setInterval(() => {
    if (sources.active()) sync();
  }, MEMORY_POLL_MS);
  const foreground = sources.onForeground(sync);
  const network = sources.onNetwork(sync);
  return () => {
    clearInterval(timer);
    foreground();
    network();
  };
}
