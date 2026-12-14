import type { Session, SessionPage } from "@nexus/kit";

/** The cloud sessions held from `GET /v1/sessions`: the first page and each older page read since, newest first. */
export interface CloudPages {
  sessions: Session[];
  /** Where the next older page starts. Null when Gateway has no more, or does not page. */
  nextCursor: string | null;
  /** It holds pages past the first: a refresh keeps them and their cursor. */
  extended: boolean;
}

/** Gateway's order: newest `createdAt` first, then the larger id first. */
export function newestFirst(a: Pick<Session, "id" | "createdAt">, b: Pick<Session, "id" | "createdAt">): number {
  return Date.parse(b.createdAt) - Date.parse(a.createdAt) || (a.id === b.id ? 0 : a.id < b.id ? 1 : -1);
}

/**
 * Each session once, in `held`'s order and then `fresh`'s new ones. Of two copies, the later `updatedAt` wins; on a tie,
 * the one in `fresh`.
 */
export function mergeSessions(held: readonly Session[], fresh: readonly Session[]): Session[] {
  const byId = new Map(held.map((session) => [session.id, session]));
  for (const session of fresh) {
    const old = byId.get(session.id);
    if (!old || Date.parse(session.updatedAt) >= Date.parse(old.updatedAt)) byId.set(session.id, session);
  }
  return [...byId.values()];
}

/**
 * The first page read again, in Gateway's order. It replaces the held sessions in its range, so a deleted one goes. The
 * held sessions older than its last one stay, with their cursor. A first page that is also the last replaces everything.
 */
export function refreshedPages(held: CloudPages | undefined, first: SessionPage): CloudPages {
  const fresh = mergeSessions([], first.sessions);
  const oldest = fresh.at(-1);
  if (!held?.extended || first.nextCursor === null || !oldest) return { sessions: fresh, nextCursor: first.nextCursor, extended: false };
  const older = held.sessions.filter((session) => newestFirst(oldest, session) < 0);
  return { sessions: [...fresh, ...older], nextCursor: held.nextCursor, extended: true };
}

/** The next older page added to the held ones. Its cursor is the new end. */
export function appendedPage(held: CloudPages, next: SessionPage): CloudPages {
  return { sessions: mergeSessions(held.sessions, next.sessions), nextCursor: next.nextCursor, extended: true };
}

/** The cursor of the next page to read, or null when there is none. */
export const moreCursor = (pages: CloudPages | undefined): string | null => pages?.nextCursor ?? null;
