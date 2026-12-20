import type { ProjectMemoryClient, ProjectMemoryState } from "@nexus/kit";
import { loadMemory, saveMemory } from "./project-memory-store";
import { runSerial, syncProject, type SyncIo, type SyncResult } from "./project-memory-sync-task";
import { savedChange, writable, type MemoryStatus, type SavedChange } from "./project-memory-view";

/**
 * Which copy a piece of work belongs to. A sign-out ends the session (`endMemorySession`), and a project that left the
 * list is cleared (`clearProjectScope`). Work that started before either one never stores what it read: a late answer
 * cannot bring back a copy the phone forgot, and a queued sync that starts after a sign-out does nothing.
 */
let session = 0;
const cleared = new Map<string, number>();
/** The access epoch of each copy: lost access bumps it, and a reset read before that is dropped. */
const epochs = new Map<string, number>();

/** Call before the sign-out removes what the phone keeps, and when an organization switch succeeds. */
export function endMemorySession(): void {
  session++;
}

/** A ticket for account-wide work (the project list): `live()` turns false at sign-out or an organization switch. */
export function sessionTicket(): { live(): boolean } {
  const at = session;
  return { live: () => at === session };
}

const clearWatchers = new Map<string, Set<() => void>>();

/**
 * Call before a project's copy is forgotten because the project left the list. A view open on that copy hears of it
 * (`watchProjectCleared`) and drops what it shows at once.
 */
export function clearProjectScope(key: string): void {
  cleared.set(key, (cleared.get(key) ?? 0) + 1);
  epochs.set(key, (epochs.get(key) ?? 0) + 1);
  for (const watcher of clearWatchers.get(key) ?? []) watcher();
}

/** Calls `watcher` when copy `key` is cleared (`clearProjectScope`); the answer stops watching. */
export function watchProjectCleared(key: string, watcher: () => void): () => void {
  const watchers = clearWatchers.get(key) ?? new Set();
  watchers.add(watcher);
  clearWatchers.set(key, watchers);
  return () => {
    watchers.delete(watcher);
    if (!watchers.size) clearWatchers.delete(key);
  };
}

/** Work on one copy, and whether its scope still holds. */
export type MemoryTicket = { key: string; live(): boolean };

/** A ticket for work on copy `key`, taken when the work is asked for: `live()` turns false once its scope ended. */
export function memoryTicket(key: string): MemoryTicket {
  const at = { session, cleared: cleared.get(key) ?? 0 };
  return { key, live: () => at.session === session && at.cleared === (cleared.get(key) ?? 0) };
}

/**
 * Keeps one change of the person's in copy `key`, made in the view that took `ticket` (when its sheet opened). It keeps
 * nothing when that scope ended or is not the view's now (sign-out, organization switch, project gone). A change that
 * queues a write needs write access now (`writable`); one that only keeps words in review, or drops a review, does
 * not. Throws when storage refuses.
 */
export function keepChange(ticket: MemoryTicket | undefined, key: string | undefined, status: MemoryStatus, apply: (stored: ProjectMemoryState) => ProjectMemoryState): SavedChange {
  if (!ticket || !key || ticket.key !== key || !ticket.live()) return "refused";
  const before = loadMemory(key);
  const next = apply(before);
  const outcome = savedChange(before, next);
  if (outcome === "refused") return outcome;
  if (JSON.stringify(next.outbox) !== JSON.stringify(before.outbox) && !writable(before, status)) return "refused";
  saveMemory(key, next);
  return outcome;
}

/** Thrown by a store whose scope ended: the sync stops, and nothing is kept. */
export class ScopeEnded extends Error {
  constructor() {
    super("project memory scope ended");
    this.name = "ScopeEnded";
  }
}

/** The stored copy behind one ticket: it reads and keeps `key`, and refuses to keep anything once the scope ended. */
export function scopedIo(ticket: MemoryTicket, projectId: string, api: ProjectMemoryClient, onState: (state: ProjectMemoryState) => void): SyncIo {
  const { key } = ticket;
  return {
    api,
    projectId,
    load: () => loadMemory(key),
    save: (next) => {
      if (!ticket.live()) throw new ScopeEnded();
      saveMemory(key, next);
      onState(next);
    },
    epoch: () => epochs.get(key) ?? 0,
    bumpEpoch: () => void epochs.set(key, (epochs.get(key) ?? 0) + 1),
    now: Date.now,
  };
}

/**
 * Asks for one sync of copy `key`, after any sync already queued for it. The ticket is taken now, so a sync that starts
 * after a sign-out, or after its project left the list, reads nothing and keeps nothing.
 */
export function startSync(key: string, projectId: string, api: ProjectMemoryClient, onState: (state: ProjectMemoryState) => void): Promise<SyncResult | "ended"> {
  const ticket = memoryTicket(key);
  return runSerial(key, async () => {
    if (!ticket.live()) return "ended" as const;
    try {
      return await syncProject(scopedIo(ticket, projectId, api, onState));
    } catch (error) {
      if (error instanceof ScopeEnded) return "ended" as const;
      throw error;
    }
  });
}
