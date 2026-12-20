/**
 * Project memory's local copy, for an app that keeps one offline (the phone): the notes, the deleted notes' last
 * revisions, the feed cursor, the outbox and the drafts that need review. It is plain data with pure functions, so an
 * app stores it as one value: the applied revisions and the next cursor are then written together, in one write.
 *
 * Gateway is the authority. The cursor is opaque: the client never reads a position from it. An event applies only
 * when its revision is newer than what the copy knows of that note, live or deleted, so a page applied twice, or an
 * old upsert after a delete, changes nothing. The outbox's rules are in `project-memory-outbox.ts`.
 */

/** Where a note came from, as Gateway labels it. */
export type ProjectNoteSource = "human" | "session" | "bot" | "imported";

/** One project note at one revision. */
export interface ProjectNote {
  id: string;
  revision: number;
  title: string;
  body: string;
  tags: string[];
  /** RFC 3339. */
  updatedAt: string;
  source?: ProjectNoteSource;
}

/** What the feed says of one note: its new state, or its deletion. */
export type ProjectNoteEvent = { kind: "upsert"; note: ProjectNote } | { kind: "delete"; id: string; revision: number };

/** A note's content as the person writes it. */
export interface ProjectNoteDraft {
  title: string;
  body: string;
  tags: string[];
}

/** The longest title Gateway keeps. */
export const NOTE_TITLE_CHARS = 200;

/**
 * A note's title, as every client makes it: the one the person gave, else the first line of the text with words in it,
 * cut to `NOTE_TITLE_CHARS`. Empty when the note has no words at all.
 */
export function noteTitle(title: string, body: string): string {
  const given = title.trim();
  const line = given || (body.split(/\r?\n/).find((text) => text.trim()) ?? "").trim();
  return [...line].slice(0, NOTE_TITLE_CHARS).join("");
}

/**
 * One change waiting to reach Gateway. `opId` is its `Idempotency-Key`, the same on every try. `generation` is the
 * project memory's generation it was made under (`Nexus-Memory-Generation`): a purge moves it, and an op of an older one
 * is never sent.
 */
type OpCommon = { opId: string; noteId: string; generation: number; createdAt: number; attempted: boolean };
export type MemoryOp =
  | ({ kind: "create" } & OpCommon & ProjectNoteDraft)
  | ({ kind: "edit"; base: number | null } & OpCommon & ProjectNoteDraft)
  | ({ kind: "delete"; base: number | null } & OpCommon);

/**
 * Why a change came back for review: the note was deleted, changed since it was read, the person may not write here,
 * the change is older than the client sends, the project's memory was purged since, or Gateway refused the change
 * itself (out of bounds).
 */
export type MemoryConflictReason = "deleted" | "changed" | "forbidden" | "expired" | "purged" | "invalid";

/** A refused change, kept with its draft until the person decides. */
export interface MemoryConflict {
  /** The refused op's id, which names the conflict. */
  id: string;
  noteId: string;
  reason: MemoryConflictReason;
  /** The person's draft; absent for a refused delete. */
  draft?: ProjectNoteDraft;
  /** The note as Gateway has it now, when it said. */
  current?: ProjectNote;
  at: number;
}

export interface ProjectMemoryState {
  v: 1;
  /** The project memory's generation the copy holds; null before the first snapshot. Nothing is queued until it is known. */
  generation: number | null;
  cursor: string | null;
  /** When the copy last read the feed or a snapshot (ms since 1970). */
  syncedAt: number | null;
  notes: Record<string, ProjectNote>;
  /** The deleted notes' last revisions, so an older upsert never brings one back. */
  gone: Record<string, number>;
  outbox: MemoryOp[];
  conflicts: MemoryConflict[];
  /** False once Gateway refused a write for lack of access. */
  canWrite: boolean;
  /**
   * Access ended: nothing shows and nothing is sent until a fresh snapshot and catch-up succeed. The outbox and the
   * drafts in review are held meanwhile.
   */
  held: boolean;
  /**
   * Writes Gateway answered with a revision only (a replay): their words show until the feed brings that revision. They
   * are never a canonical note, so the feed's note at that revision still applies.
   */
  landed: Record<string, ProjectNoteDraft & { revision: number }>;
}

/** How long Gateway keeps the feed, deletions and receipts: a copy older than this starts from a snapshot. */
export const MEMORY_OFFLINE_WINDOW_MS = 30 * 24 * 60 * 60 * 1000;

/**
 * The oldest change the client still sends: a day inside the window, so its receipt and its base revision are still
 * there when it lands. An older one waits for the person in review.
 */
export const MEMORY_OP_MAX_AGE_MS = 29 * 24 * 60 * 60 * 1000;

/**
 * Note `id` of a record keyed by note ID, only when the record holds it itself: a Gateway note ID such as `constructor`
 * or `__proto__` must never read what every object inherits.
 */
export const own = <T>(record: Readonly<Record<string, T>>, id: string): T | undefined => (Object.prototype.hasOwnProperty.call(record, id) ? record[id] : undefined);

/** Sets note `id` of a record as its own key, whatever the ID (`record[id] = …` with `__proto__` would set the prototype). */
const put = <T>(record: Record<string, T>, id: string, value: T): void => {
  Object.defineProperty(record, id, { value, enumerable: true, writable: true, configurable: true });
};

export const emptyMemoryState = (): ProjectMemoryState => ({ v: 1, generation: null, cursor: null, syncedAt: null, notes: {}, gone: {}, outbox: [], conflicts: [], canWrite: true, held: false, landed: {} });

/** Whether the copy must start from a snapshot: it never read one, or it was away longer than Gateway remembers. */
export function needsSnapshot(state: ProjectMemoryState, now: number): boolean {
  return state.cursor === null || state.syncedAt === null || now - state.syncedAt > MEMORY_OFFLINE_WINDOW_MS;
}

/** The newest revision the copy knows of note `id`, live or deleted; 0 when it knows none. */
export function knownRevision(state: Pick<ProjectMemoryState, "notes" | "gone">, id: string): number {
  return Math.max(own(state.notes, id)?.revision ?? 0, own(state.gone, id) ?? 0);
}

/**
 * One event, applied only when it is newer than what the copy knows. A deletion is final for its note ID: no upsert of
 * that ID applies after it, whatever its revision (Gateway never reuses a deleted ID).
 */
export function applyEvent(state: ProjectMemoryState, event: ProjectNoteEvent): ProjectMemoryState {
  const id = event.kind === "upsert" ? event.note.id : event.id;
  const revision = event.kind === "upsert" ? event.note.revision : event.revision;
  if (revision <= knownRevision(state, id) || (event.kind === "upsert" && own(state.gone, id) !== undefined)) return state;
  const notes = { ...state.notes };
  const gone = { ...state.gone };
  const landed = { ...state.landed };
  if ((own(landed, id)?.revision ?? Infinity) <= revision) delete landed[id];
  let conflicts = state.conflicts;
  if (event.kind === "upsert") put(notes, id, event.note);
  else {
    delete notes[id];
    delete landed[id];
    put(gone, id, revision);
    // A deleted note's text goes from review too: the person's own draft stays.
    if (conflicts.some((c) => c.noteId === id && c.current)) conflicts = conflicts.map((c) => (c.noteId === id ? withoutCurrent(c) : c));
  }
  return { ...state, notes, gone, landed, conflicts };
}

/** A page of the feed and the cursor after it, as one new state: store it in one write. */
export function applyChanges(state: ProjectMemoryState, events: readonly ProjectNoteEvent[], cursor: string, now: number): ProjectMemoryState {
  return { ...events.reduce(applyEvent, state), cursor, syncedAt: now };
}

/**
 * A whole snapshot and its cursor: the copy's notes become the snapshot's. A cached note the snapshot lacks goes from
 * the cache, but is not taken as deleted: a note changed after the snapshot's head is left out of later pages, and the
 * changes after the cursor bring it. Only a deletion Gateway reported makes an ID gone. Apply the catch-up and reconcile
 * the outbox in the same write (`applyReset` in `project-memory-outbox.ts`).
 */
export function replaceWithSnapshot(state: ProjectMemoryState, notes: readonly ProjectNote[], cursor: string, now: number): ProjectMemoryState {
  const fresh: Record<string, ProjectNote> = {};
  for (const note of notes) if (own(state.gone, note.id) === undefined) put(fresh, note.id, note);
  return { ...state, notes: fresh, cursor, syncedAt: now };
}

/**
 * The copy after its access ended: every text Gateway gave goes (the notes, the notes kept in review, the deletions)
 * with the cursor. The outbox and the drafts in review stay, held: they are the person's own words, nothing shows or is
 * sent until a fresh snapshot succeeds, Gateway checks each write when it arrives, and sign-out clears them.
 */
export function forgetNotes(state: ProjectMemoryState): ProjectMemoryState {
  const conflicts = state.conflicts.map(withoutCurrent);
  return { ...state, notes: {}, gone: {}, landed: {}, conflicts, cursor: null, syncedAt: null, held: true };
}

/** A conflict without the note text Gateway gave, which may no longer be readable. */
export const withoutCurrent = ({ current: _current, ...rest }: MemoryConflict): MemoryConflict => rest;

/** A row the view shows: the note with the person's pending change on it. */
export interface ProjectNoteRow {
  id: string;
  title: string;
  body: string;
  tags: string[];
  updatedAt: string;
  source?: ProjectNoteSource;
  /** The revision the row shows, which an edit or a delete of it names; 0 for a note not created yet. */
  revision: number;
  /** The newest waiting op of the person's the row shows, if any: an editor opened on the row is based on it. */
  pendingOp?: string;
  /** A change of the person's has not reached Gateway yet. */
  pending: boolean;
}

/** The notes as the person sees them: newest first, pending changes on them, and a pending delete hidden. */
export function visibleNotes(state: ProjectMemoryState): ProjectNoteRow[] {
  if (state.held) return [];
  const latest = new Map<string, MemoryOp>();
  for (const op of state.outbox) latest.set(op.noteId, op);
  const rows: ProjectNoteRow[] = [];
  const seen = new Set<string>();
  for (const note of Object.values(state.notes)) {
    seen.add(note.id);
    const op = latest.get(note.id);
    if (op?.kind === "delete") continue;
    const landed = own(state.landed, note.id);
    const shown = landed && landed.revision > note.revision ? { ...note, ...landed } : note;
    rows.push(op ? { ...shown, title: op.title, body: op.body, tags: op.tags, pending: true, pendingOp: op.opId } : { ...shown, pending: false });
  }
  for (const [id, landed] of Object.entries(state.landed)) {
    if (seen.has(id) || own(state.gone, id) !== undefined || latest.get(id)?.kind === "delete") continue;
    seen.add(id);
    const op = latest.get(id);
    const words = op && op.kind !== "delete" ? { title: op.title, body: op.body, tags: op.tags } : landed;
    rows.push({ id, ...words, revision: landed.revision, updatedAt: new Date(0).toISOString(), pending: !!op, ...(op ? { pendingOp: op.opId } : {}) });
  }
  for (const op of latest.values()) {
    // A deleted note's ID never shows again: words refused for it live in review only.
    if (op.kind === "delete" || seen.has(op.noteId) || own(state.gone, op.noteId) !== undefined) continue;
    // A create not answered yet; an edit of a note the copy no longer has stays in the outbox until it is refused.
    if (op.kind === "create") rows.push({ id: op.noteId, title: op.title, body: op.body, tags: op.tags, revision: 0, updatedAt: new Date(op.createdAt).toISOString(), pending: true, pendingOp: op.opId });
  }
  return rows.sort((a, b) => (a.pending === b.pending ? b.updatedAt.localeCompare(a.updatedAt) : a.pending ? -1 : 1));
}

/**
 * What an editor or a delete confirmation was opened on: the row's revision and newest waiting op, and the generation
 * the copy held. A save names it, so a save made on an older view goes to review instead of over newer words.
 */
export interface MemorySeen {
  revision: number;
  generation: number | null;
  pendingOp?: string;
}

/** What the person sees of `row` now, for an editor or a delete confirmation to keep. */
export const seenOf = (state: ProjectMemoryState, row: ProjectNoteRow): MemorySeen => ({ revision: row.revision, generation: state.generation, ...(row.pendingOp ? { pendingOp: row.pendingOp } : {}) });

/** The rows that hold every word of `query`, in title, body or tags, any case. An empty query keeps every row. */
export function searchNotes(rows: readonly ProjectNoteRow[], query: string): ProjectNoteRow[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  if (!words.length) return [...rows];
  return rows.filter((row) => {
    const text = `${row.title}\n${row.body}\n${row.tags.join(" ")}`.toLowerCase();
    return words.every((word) => text.includes(word));
  });
}
