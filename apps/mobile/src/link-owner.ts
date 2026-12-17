/**
 * Which computer runs a session, asked over the device links instead of read from its history. A phone with no copy of
 * the session's key cannot open its history, so the history cannot name the computer. Each candidate gets a watch that
 * asks for no backlog (LINK.md, section 5): the computer that runs the session answers with its control state, and any
 * other ends the watch with an error (`unknown_thread`). Only a link the computer accepted carries an answer: this adds
 * no trust of its own. Pure TypeScript, so vitest runs it.
 */
import type { WatchListener } from "@nexus/kit/link/device-link";

/** At most this many computers are asked at once. */
export const MAX_ASKED = 8;

/** What the search needs of the app's device links (`computer-links.ts`). */
export interface OwnerLinks {
  acquire(computerId: string): () => void;
  watch(computerId: string, threadId: string, after: number, listener: WatchListener): () => void;
}

/**
 * Asks each of `computerIds` whether it runs `threadId`, and calls `found` once with the first that does. Every other
 * watch and link ends then. Returns the stop: it ends whatever still asks.
 */
export function findLinkComputer(links: OwnerLinks, computerIds: readonly string[], threadId: string, found: (computerId: string) => void): () => void {
  const asking = new Map<string, () => void>();
  let done = false;
  const end = (computerId: string) => {
    asking.get(computerId)?.();
    asking.delete(computerId);
  };
  const endAll = () => {
    for (const computerId of [...asking.keys()]) end(computerId);
  };
  for (const computerId of computerIds.slice(0, MAX_ASKED)) {
    if (done) break;
    const release = links.acquire(computerId);
    let unwatch: (() => void) | undefined;
    let ended = false;
    asking.set(computerId, () => {
      ended = true;
      unwatch?.();
      release();
    });
    unwatch = links.watch(computerId, threadId, Number.MAX_SAFE_INTEGER, {
      control: () => {
        if (done) return;
        done = true;
        endAll();
        found(computerId);
      },
      error: () => end(computerId),
    });
    // The answer came before the watch returned (a control state already known): the watch ends now.
    if (ended) unwatch();
  }
  return () => {
    done = true;
    endAll();
  };
}
