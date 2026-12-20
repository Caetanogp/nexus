/**
 * Project memory's outbox: the person's changes made while the app could not reach Gateway, or before it answered.
 *
 * - Each op keeps one `opId`, its `Idempotency-Key`, on every try. A lost answer is retried with the same key, and
 *   Gateway replays the first answer, so one change lands once.
 * - An edit or a delete names the revision the person saw when they made it (`base`, sent as `If-Match`). An op queued
 *   behind another op of the same note gets its base when that op settles, so changes go in order per note.
 * - An op never tried yet may still change (a second edit replaces its words). One that was tried never changes, or
 *   its key would name another request.
 * - Each op names the generation it was made under. A purge moves the generation, and an op of an older one is never
 *   sent: it goes to review.
 * - A refused op moves to review with the person's draft. A deleted note is never brought back by a queued edit.
 * - Nothing is queued or sent while the copy is held (access ended) or before its first snapshot.
 */
import {
  applyChanges,
  applyEvent,
  MEMORY_OP_MAX_AGE_MS,
  replaceWithSnapshot,
  withoutCurrent,
  type MemoryConflict,
  type MemoryConflictReason,
  type MemoryOp,
  type MemorySeen,
  type ProjectMemoryState,
  type ProjectNote,
  type ProjectNoteDraft,
  type ProjectNoteEvent,
  forgetNotes,
  own,
} from "./project-memory-sync";

const draftOf = (op: MemoryOp): ProjectNoteDraft | undefined => (op.kind === "delete" ? undefined : { title: op.title, body: op.body, tags: op.tags });
const opsOf = (state: ProjectMemoryState, noteId: string) => state.outbox.filter((op) => op.noteId === noteId);
/** Whether the person can queue a change, and the outbox may drain: the copy knows its generation, is not held, and may write. */
export const canQueue = (state: ProjectMemoryState): state is ProjectMemoryState & { generation: number } => state.generation !== null && !state.held && state.canWrite;
/** Whether note `id` is there to edit or delete: live, or landed and not yet in the feed, and not deleted. */
const editable = (state: ProjectMemoryState, id: string) => own(state.gone, id) === undefined && (!!own(state.notes, id) || !!own(state.landed, id));

/** A new note, queued. `noteId` and `opId` are fresh ids the caller made (UUIDs). */
export function enqueueCreate(state: ProjectMemoryState, ids: { opId: string; noteId: string }, draft: ProjectNoteDraft, now: number): ProjectMemoryState {
  if (!canQueue(state)) return state;
  return { ...state, outbox: [...state.outbox, { kind: "create", ...ids, generation: state.generation, ...draft, createdAt: now, attempted: false }] };
}

/** A save the copy cannot queue, kept in review so no words are lost. */
function toReview(state: ProjectMemoryState, id: string, noteId: string, reason: MemoryConflictReason, draft: ProjectNoteDraft | undefined, now: number): ProjectMemoryState {
  return { ...state, conflicts: [...state.conflicts, { id, noteId, reason, ...(draft ? { draft } : {}), at: now }] };
}

/**
 * Why a save made on `seen` cannot go as it is: the memory was purged since the view opened, or the note moved on (a
 * newer waiting op of the person's, or one that settled since). Undefined: it can go.
 */
function staleSave(state: ProjectMemoryState, noteId: string, seen: MemorySeen): MemoryConflictReason | undefined {
  if (seen.generation !== state.generation) return "purged";
  if (state.held) return "forbidden";
  const last = opsOf(state, noteId).at(-1);
  if ((last?.opId ?? undefined) !== seen.pendingOp) return "changed";
  return undefined;
}

/**
 * An edit of note `noteId` made on what the person saw (`seenOf` of the row when the editor opened), queued. A save made
 * on an older view (a purge since, or newer words of the person's own) goes to review with its words. Unchanged when the
 * note is not loaded or a delete of it waits.
 */
export function enqueueEdit(state: ProjectMemoryState, ids: { opId: string; noteId: string }, draft: ProjectNoteDraft, seen: MemorySeen, now: number): ProjectMemoryState {
  // Words typed on a view that a purge or a hold has since taken away are kept in review, not dropped.
  if (seen.generation === null) return state;
  const stale = staleSave(state, ids.noteId, seen);
  if (stale) return toReview(state, ids.opId, ids.noteId, stale, draft, now);
  if (!canQueue(state)) return state;
  if (own(state.gone, ids.noteId) !== undefined) return toReview(state, ids.opId, ids.noteId, "deleted", draft, now);
  const last = opsOf(state, ids.noteId).at(-1);
  if (last?.kind === "delete" || (!last && !editable(state, ids.noteId))) return state;
  // The merged op takes the new op's ID (it was never sent): an editor opened on the older words no longer matches it.
  if (last && !last.attempted) return { ...state, outbox: state.outbox.map((op) => (op === last ? { ...op, ...draft, opId: ids.opId } : op)) };
  const base = last ? null : seen.revision;
  return { ...state, outbox: [...state.outbox, { kind: "edit", ...ids, base, generation: state.generation, ...draft, createdAt: now, attempted: false }] };
}

/**
 * A delete of note `noteId` confirmed on what the person saw, queued. A delete confirmed on an older view goes to review.
 * A note whose create never left the phone just goes, with nothing sent. Edits not tried yet go too: the delete
 * replaces them.
 */
export function enqueueDelete(state: ProjectMemoryState, ids: { opId: string; noteId: string }, seen: MemorySeen, now: number): ProjectMemoryState {
  if (!canQueue(state)) return state;
  const stale = staleSave(state, ids.noteId, seen);
  if (stale) return toReview(state, ids.opId, ids.noteId, stale, undefined, now);
  const mine = opsOf(state, ids.noteId);
  if (mine.some((op) => op.kind === "create" && !op.attempted)) return { ...state, outbox: state.outbox.filter((op) => op.noteId !== ids.noteId) };
  const outbox = state.outbox.filter((op) => !(op.noteId === ids.noteId && op.kind === "edit" && !op.attempted));
  const last = outbox.filter((op) => op.noteId === ids.noteId).at(-1);
  if (last?.kind === "delete" || (!last && !editable(state, ids.noteId))) return { ...state, outbox };
  const base = last ? null : seen.revision;
  return { ...state, outbox: [...outbox, { kind: "delete", ...ids, base, generation: state.generation, createdAt: now, attempted: false }] };
}

/** Every op older than `MEMORY_OP_MAX_AGE_MS` goes to review: it is sent again only as a new op, by the person. */
export function expireOps(state: ProjectMemoryState, now: number): ProjectMemoryState {
  let next = state;
  for (const op of state.outbox) {
    if (now - op.createdAt <= MEMORY_OP_MAX_AGE_MS || !next.outbox.includes(op)) continue;
    // A tried create whose note is here landed: what waits behind it starts from its revision 1.
    if (op.kind === "create" && op.attempted && own(next.notes, op.noteId)) next = dropAndAdvance(next, op, 1);
    else next = refuseNote(next, op.noteId, "expired", now);
  }
  return next;
}

/**
 * The op to send next: the oldest that is not too old, and none while the copy is held or has no generation. Store the
 * state it gives, with `markAttempted`, before sending.
 */
export function nextOp(state: ProjectMemoryState, now: number): { state: ProjectMemoryState; op: MemoryOp | undefined } {
  if (!canQueue(state)) return { state, op: undefined };
  const fresh = expireOps(state, now);
  return { state: fresh, op: fresh.outbox[0] };
}

/** Op `opId` is about to be sent: from now on it never changes. */
export function markAttempted(state: ProjectMemoryState, opId: string): ProjectMemoryState {
  return { ...state, outbox: state.outbox.map((op) => (op.opId === opId ? { ...op, attempted: true } : op)) };
}

/**
 * The generation Gateway reported (a snapshot, a changes page, `GET /memory`). A new one means the project's memory was
 * purged: every op made under another generation goes to review, never sent, and the deletions known before go too.
 */
export function applyGeneration(state: ProjectMemoryState, generation: number, now: number): ProjectMemoryState {
  if (state.generation === generation) return state;
  if (state.generation === null) return { ...state, generation };
  // A purge erased every note: what the copy held of the old generation goes, from review too.
  let next: ProjectMemoryState = { ...state, generation, notes: {}, gone: {}, landed: {}, conflicts: state.conflicts.map(withoutCurrent) };
  for (const noteId of [...new Set(state.outbox.filter((op) => op.generation !== generation).map((op) => op.noteId))]) next = refuseNote(next, noteId, "purged", now);
  return next;
}

/** A fresh start from Gateway: the snapshot (every page) and the changes read after its cursor until caught up. */
export interface MemoryReset {
  generation: number;
  /** Whether the person may write here now (`access.write` of `GET /memory`, read just before). */
  canWrite: boolean;
  notes: readonly ProjectNote[];
  /** The snapshot's cursor. */
  cursor: string;
  /** The changes after `cursor`, every page, in order. */
  changes: readonly ProjectNoteEvent[];
  /** The cursor after the last changes page. */
  changesCursor: string;
}

/**
 * A reset as one new state, to store in one write: the generation, the snapshot, the catch-up and the outbox
 * reconciled together, so no stored state holds the new cursor with an outbox not reconciled against it. It ends a hold.
 */
export function applyReset(state: ProjectMemoryState, reset: MemoryReset, now: number): ProjectMemoryState {
  const generation = applyGeneration(state, reset.generation, now);
  const caughtUp = applyChanges(replaceWithSnapshot(generation, reset.notes, reset.cursor, now), reset.changes, reset.changesCursor, now);
  // A replay's words stay only while the caught-up note is older than them; a note gone by now takes them with it.
  const landed = Object.fromEntries(Object.entries(caughtUp.landed).filter(([id, entry]) => (own(caughtUp.notes, id)?.revision ?? Infinity) < entry.revision));
  // Review shows the note as it is now, or nothing when it is no longer there.
  const conflicts = caughtUp.conflicts.map((c) => (c.current && own(caughtUp.notes, c.noteId) ? { ...c, current: own(caughtUp.notes, c.noteId)! } : withoutCurrent(c)));
  let next: ProjectMemoryState = { ...caughtUp, landed, conflicts, held: false, canWrite: reset.canWrite };
  if (!reset.canWrite) {
    // Read only now: the held changes wait in review, never sent.
    for (const noteId of [...new Set(next.outbox.map((op) => op.noteId))]) next = refuseNote(next, noteId, "forbidden", now);
    return next;
  }
  return reconcileOutbox(next, now);
}

/**
 * Gateway said the memory was purged (a write refused for its generation, or a 410 with reason `purged`): the notes of
 * that generation go at once, so no failed snapshot leaves purged text showing. Every op made under `generation` or
 * before goes to review with its words, never sent. Nothing queues or shows until a reset brings the new generation.
 */
export function forgetPurged(state: ProjectMemoryState, generation: number | null, now: number): ProjectMemoryState {
  const upTo = generation ?? state.generation ?? Infinity;
  const stale = [...new Set(state.outbox.filter((op) => op.generation <= upTo).map((op) => op.noteId))];
  const voided = stale.reduce<ProjectMemoryState>((acc, noteId) => refuseNote(acc, noteId, "purged", now), state);
  return { ...forgetNotes(voided), generation: null };
}

/** What Gateway said of one op. */
export type MemoryOpOutcome =
  /** A create or an edit landed: the note as it is now. */
  | { kind: "saved"; note: ProjectNote }
  /** A create or an edit landed, answered by a replay that carries only its revision: the op's own words show. */
  | { kind: "landed"; revision: number }
  /** A delete landed: the note's final revision. */
  | { kind: "deleted"; revision: number }
  /** Refused: why, and what Gateway has now when it said (a note, or a deletion's revision). */
  | { kind: "refused"; reason: MemoryConflictReason; current?: ProjectNote; deletedAt?: number }
  /** No answer, or one to try again later with the same key: nothing changes. */
  | { kind: "retry" };

/** Op `opId`'s answer, applied. */
export function settleOp(state: ProjectMemoryState, opId: string, outcome: MemoryOpOutcome, now: number): ProjectMemoryState {
  const op = state.outbox.find((entry) => entry.opId === opId);
  if (!op || outcome.kind === "retry") return state;
  if (outcome.kind === "saved") return dropAndAdvance(applyEvent(state, { kind: "upsert", note: outcome.note }), op, outcome.note.revision);
  if (outcome.kind === "landed") {
    // Not a canonical note: the feed brings the note at this revision, with its provenance and times.
    const words = draftOf(op);
    const landed = words && own(state.gone, op.noteId) === undefined ? { ...state.landed, [op.noteId]: { ...words, revision: outcome.revision } } : state.landed;
    return dropAndAdvance({ ...state, landed }, op, outcome.revision);
  }
  if (outcome.kind === "deleted") {
    const gone = applyEvent(state, { kind: "delete", id: op.noteId, revision: outcome.revision });
    return { ...gone, outbox: gone.outbox.filter((entry) => entry.noteId !== op.noteId) };
  }
  let next = state;
  if (outcome.current) next = applyEvent(next, { kind: "upsert", note: outcome.current });
  if (outcome.deletedAt !== undefined) next = applyEvent(next, { kind: "delete", id: op.noteId, revision: outcome.deletedAt });
  // Gateway says no live note has this ID, without its last revision: the cached note and the replay's words go now,
  // and the feed's deletion follows. The person's words go to review below.
  else if (outcome.reason === "deleted") next = evictNote(next, op.noteId);
  // The generation moved under this op: no op made under it, or before, may be sent.
  if (outcome.reason === "purged") return forgetPurged(next, op.generation, now);
  if (outcome.reason !== "forbidden") return refuseNote(next, op.noteId, outcome.reason, now, outcome.current);
  // No write of this person's can land here now: every waiting change goes to review, and the view turns read-only.
  const notes = [...new Set(next.outbox.map((entry) => entry.noteId))];
  return notes.reduce<ProjectMemoryState>((acc, noteId) => refuseNote(acc, noteId, "forbidden", now), { ...next, canWrite: false });
}

/** Note `noteId` leaves the copy (its text, its replay overlay and review's copy of it), with no deletion recorded. */
function evictNote(state: ProjectMemoryState, noteId: string): ProjectMemoryState {
  const without = <T>(record: Record<string, T>) => Object.fromEntries(Object.entries(record).filter(([id]) => id !== noteId));
  return { ...state, notes: without(state.notes), landed: without(state.landed), conflicts: state.conflicts.map((c) => (c.noteId === noteId ? withoutCurrent(c) : c)) };
}

/** Drops a landed op and gives the next op of its note the revision it landed at. */
function dropAndAdvance(state: ProjectMemoryState, done: MemoryOp, revision: number): ProjectMemoryState {
  let advanced = false;
  const outbox = state.outbox.flatMap((op) => {
    if (op.opId === done.opId) return [];
    if (!advanced && op.noteId === done.noteId && op.kind !== "create") {
      advanced = true;
      return [op.base === null ? { ...op, base: revision } : op];
    }
    return [op];
  });
  return { ...state, outbox };
}

/**
 * Every waiting op of note `noteId` leaves the outbox. The person's latest words go to review, once. A refused delete
 * of a note that is deleted anyway needs no review.
 */
function refuseNote(state: ProjectMemoryState, noteId: string, reason: MemoryConflictReason, now: number, current?: ProjectNote): ProjectMemoryState {
  const mine = opsOf(state, noteId);
  if (!mine.length) return state;
  const outbox = state.outbox.filter((op) => op.noteId !== noteId);
  const final = mine.at(-1)!;
  if (reason === "deleted" && final.kind === "delete") return { ...state, outbox };
  const words = [...mine].reverse().map(draftOf).find(Boolean);
  // A refused delete keeps no words: its review offers to delete again or to let it go.
  const draft = final.kind === "delete" ? undefined : words;
  const conflict: MemoryConflict = { id: mine[0]!.opId, noteId, reason, ...(draft ? { draft } : {}), ...(current ? { current } : {}), at: now };
  return { ...state, outbox, conflicts: [...state.conflicts, conflict] };
}

/**
 * The outbox after a reset: a tried create whose note is now there landed before, and the op behind it starts from
 * revision 1, the create's own; an op too old to send waits for the person (`expireOps`). Nothing is refused from a
 * note's absence: Gateway answers each op from its own state (a deleted note's 409 `note_deleted`).
 */
export function reconcileOutbox(state: ProjectMemoryState, now: number): ProjectMemoryState {
  let next = state;
  for (const noteId of [...new Set(state.outbox.map((op) => op.noteId))]) {
    const first = opsOf(next, noteId)[0];
    if (first?.kind === "create" && first.attempted && own(next.notes, noteId)) next = dropAndAdvance(next, first, 1);
  }
  return expireOps(next, now);
}

/** What the person may do with a change in review. */
export type MemoryConflictChoice = "discard" | "save-new" | "apply-again";

/**
 * The choices a review offers: let it go; save the words as a new note; or apply the change again over the note as it
 * is now, which needs the note to be there and the person to be able to write. A held copy offers only to let it go.
 */
export function conflictChoices(state: ProjectMemoryState, conflict: MemoryConflict): MemoryConflictChoice[] {
  const choices: MemoryConflictChoice[] = ["discard"];
  if (!canQueue(state)) return choices;
  if (conflict.draft) choices.push("save-new");
  if (editable(state, conflict.noteId) && conflict.reason !== "invalid") choices.push("apply-again");
  return choices;
}

/**
 * The person's choice for conflict `id`. `ids` are fresh ids for the op it queues (and the new note's). `seen` is what
 * the review showed of the note (`seenOf` its row) for "apply-again".
 */
export function resolveConflict(
  state: ProjectMemoryState,
  id: string,
  choice: MemoryConflictChoice,
  ids: { opId: string; noteId: string },
  seen: MemorySeen,
  now: number,
): ProjectMemoryState {
  const conflict = state.conflicts.find((entry) => entry.id === id);
  if (!conflict || !conflictChoices(state, conflict).includes(choice)) return state;
  const rest = { ...state, conflicts: state.conflicts.filter((entry) => entry !== conflict) };
  if (choice === "discard") return rest;
  if (choice === "save-new") return enqueueCreate(rest, ids, conflict.draft!, now);
  const target = { opId: ids.opId, noteId: conflict.noteId };
  return conflict.draft ? enqueueEdit(rest, target, conflict.draft, seen, now) : enqueueDelete(rest, target, seen, now);
}
