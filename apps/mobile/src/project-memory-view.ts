import type { MemoryConflict, MemoryConflictChoice, MemorySeen, ProjectMemoryState } from "@nexus/kit";
import type { SyncResult } from "./project-memory-sync-task";

/** How the memory view stands: syncing, or how the last sync ended. */
export type MemoryStatus = SyncResult | "syncing";

/**
 * Whether the person may write here now: the copy knows its generation, may write, is not held, and memory is not
 * paused, off or forgotten. Write actions show only then, and a save that queues a write is kept only then.
 */
export function writable(state: ProjectMemoryState, status: MemoryStatus): boolean {
  return state.generation !== null && state.canWrite && !state.held && status !== "paused" && status !== "off" && status !== "forgotten";
}

/** What a change came to (`savedChange`). */
export type SavedChange = "queued" | "review" | "refused";

/**
 * What a save came to, from the stored copy before and after it: kept for review (a new conflict holds the words),
 * queued (the outbox or review changed otherwise), or refused (nothing changed, so nothing was kept: the editor stays
 * open with its words).
 */
export function savedChange(before: ProjectMemoryState, after: ProjectMemoryState): SavedChange {
  const known = new Set(before.conflicts.map((entry) => entry.id));
  if (after.conflicts.some((entry) => !known.has(entry.id))) return "review";
  const same = (a: unknown, b: unknown) => a === b || JSON.stringify(a) === JSON.stringify(b);
  return same(after.outbox, before.outbox) && same(after.conflicts, before.conflicts) ? "refused" : "queued";
}

/**
 * Whether an open editor closes: only when its words are kept (queued, or in review), or when it holds nothing the
 * person typed. A refused save or a storage failure (`failed`) keeps it open with its words.
 */
export function closesEditor(outcome: SavedChange | "failed" | undefined, unchanged: boolean): boolean {
  return unchanged || outcome === "queued" || outcome === "review";
}

/**
 * What "Apply again" is based on: the note as review shows it (`conflict.current`). Undefined, so "Apply again" is not
 * offered, when review shows no current note, or when a newer change of the person's waits on the note: review does
 * not show that change, and "Apply again" would replace it or queue behind it. It reads the stored outbox, not the
 * rows: a waiting delete hides its row. The page takes it when the sheet opens and asks again on each render, so a
 * change queued meanwhile withdraws it too.
 */
export function reviewBasis(state: ProjectMemoryState, conflict: MemoryConflict): MemorySeen | undefined {
  if (!conflict.current) return undefined;
  if (state.outbox.some((op) => op.noteId === conflict.noteId)) return undefined;
  return { revision: conflict.current.revision, generation: state.generation };
}

/**
 * The review choices to show: without write access now (paused, off, held, read-only) only discard, which sends
 * nothing; without a basis (`reviewBasis`) no "Apply again".
 */
export function reviewChoices(choices: readonly MemoryConflictChoice[], basis: MemorySeen | undefined, canWrite: boolean): MemoryConflictChoice[] {
  return choices.filter((choice) => choice === "discard" || (canWrite && (choice !== "apply-again" || !!basis)));
}
