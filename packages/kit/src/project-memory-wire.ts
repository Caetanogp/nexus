/**
 * Project memory on the wire: Gateway's shapes (the project memory contract) and what each answer means to a client
 * that keeps an offline copy. Pure functions, so every branch is tested without a network.
 */
import type { MemoryOpOutcome } from "./project-memory-outbox";
import type { ProjectNote, ProjectNoteEvent, ProjectNoteSource } from "./project-memory-sync";

/** Gateway's `Note`, with the fields a client reads. */
export interface WireNote {
  id: string;
  revision: number;
  title: string;
  body: string;
  tags?: string[];
  updatedAt: string;
  updatedBy?: { kind?: string };
}

/** Gateway's `Change`. */
export type WireChange = { op: "upsert"; note: WireNote } | { op: "delete"; tombstone: { id: string; revision: number } };

/** `GET /v1/projects/{id}/memory`. */
export interface WireMemoryState {
  enabled: boolean;
  memberWrite: boolean;
  generation: number;
  version: number;
  access: { read: boolean; write: boolean; admin: boolean };
}

const isObject = (value: unknown): value is Record<string, unknown> => typeof value === "object" && value !== null && !Array.isArray(value);
const isText = (value: unknown): value is string => typeof value === "string";
const isRevision = (value: unknown): value is number => Number.isSafeInteger(value) && (value as number) >= 0;

/** Whether a body is a note a copy may keep: every field it reads, of the right type. */
export function isWireNote(value: unknown): value is WireNote {
  if (!isObject(value)) return false;
  const { id, revision, title, body, tags, updatedAt } = value;
  return isText(id) && id !== "" && isRevision(revision) && isText(title) && isText(body) && isText(updatedAt) && (tags === undefined || (Array.isArray(tags) && tags.every(isText)));
}

/** A time as Gateway writes it: ISO 8601 in UTC, such as `2026-12-19T12:00:00.000Z`. */
const isTime = (value: unknown): value is string => isText(value) && /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d{1,9})?Z$/.test(value) && !Number.isNaN(Date.parse(value));
/** Gateway's `Provenance`: who made a change, of a kind the contract names. */
const isProvenance = (value: unknown): boolean => isObject(value) && isText(value.kind) && SOURCES.includes(value.kind);

/** Gateway's whole `Tombstone`: the note, its project, its final revision, when and by whom it was deleted. */
export function isTombstone(value: unknown): boolean {
  if (!isObject(value)) return false;
  return isText(value.id) && value.id !== "" && isText(value.projectId) && value.projectId !== "" && isRevision(value.revision) && isTime(value.deletedAt) && isProvenance(value.deletedBy);
}

const isChange = (value: unknown): value is WireChange =>
  isObject(value) && ((value.op === "upsert" && isWireNote(value.note)) || (value.op === "delete" && isObject(value.tombstone) && isText(value.tombstone.id) && isRevision(value.tombstone.revision)));

export const isMemoryState = (value: unknown): value is WireMemoryState =>
  isObject(value) && typeof value.enabled === "boolean" && isRevision(value.generation) && isObject(value.access) && typeof value.access.read === "boolean" && typeof value.access.write === "boolean";

export const isChangesPage = (value: unknown): value is { changes: WireChange[]; cursor: string; generation: number; hasMore: boolean } =>
  isObject(value) && Array.isArray(value.changes) && value.changes.every(isChange) && isText(value.cursor) && value.cursor !== "" && isRevision(value.generation) && typeof value.hasMore === "boolean";

export const isSnapshotPage = (value: unknown): value is { notes: WireNote[]; generation: number; cursor: string; nextPageToken: string | null } =>
  isObject(value) &&
  Array.isArray(value.notes) &&
  value.notes.every(isWireNote) &&
  isText(value.cursor) &&
  value.cursor !== "" &&
  isRevision(value.generation) &&
  // The last page says so with an explicit null: a missing token is a cut answer, not the end.
  (value.nextPageToken === null || (isText(value.nextPageToken) && value.nextPageToken !== ""));

const SOURCES: readonly string[] = ["human", "session", "bot", "imported"] satisfies ProjectNoteSource[];

/** A wire note as the copy keeps it: its source is the kind of its last change. */
export function noteFromWire(note: WireNote): ProjectNote {
  const kind = note.updatedBy?.kind;
  const source = kind && SOURCES.includes(kind) ? { source: kind as ProjectNoteSource } : {};
  return { id: note.id, revision: note.revision, title: note.title, body: note.body, tags: note.tags ?? [], updatedAt: note.updatedAt, ...source };
}

export const eventFromWire = (change: WireChange): ProjectNoteEvent =>
  change.op === "upsert" ? { kind: "upsert", note: noteFromWire(change.note) } : { kind: "delete", id: change.tombstone.id, revision: change.tombstone.revision };

/** One answer, read: its status, its body as JSON when it is JSON, and Gateway's error code and details. */
export interface MemoryReply {
  status: number;
  data: unknown;
  code?: string;
  details: Record<string, unknown>;
}

/** Reads an answer without throwing: a body that is not JSON reads as no body. */
export async function readReply(response: Response): Promise<MemoryReply> {
  const text = await response.text().catch(() => "");
  let data: unknown;
  try {
    data = text ? JSON.parse(text) : undefined;
  } catch {
    data = undefined;
  }
  const error = (data as { error?: { code?: unknown; details?: unknown } } | undefined)?.error;
  const code = typeof error?.code === "string" ? error.code : undefined;
  const details = error?.details && typeof error.details === "object" ? (error.details as Record<string, unknown>) : {};
  return { status: response.status, data, ...(code ? { code } : {}), details };
}

/**
 * What an answer says of the project's memory as a whole, whatever was asked, or `undefined` when it is about the call
 * itself:
 * - `off`: memory is not on here (the flag, or projects off): hide it, keep the copy and the outbox;
 * - `forget`: the person may no longer read this project: forget its notes, hold the outbox;
 * - `paused`: memory is switched off, archived, or not ready: keep everything, send nothing;
 * - `purged`: a 410 for a purge: forget the notes now (`forgetPurged`), then read a fresh snapshot;
 * - `reset`: the cursor or page no longer works: read a fresh snapshot;
 * - `retry`: no usable answer (the network, a 5xx, an uncoded answer): try again later with the same keys.
 */
export type MemoryScope = "off" | "forget" | "paused" | "purged" | "reset" | "retry";

export function scopeOf(reply: MemoryReply): MemoryScope | undefined {
  const { status, code } = reply;
  if (status >= 200 && status < 300) return undefined;
  if ((status === 404 && code === "not_found") || (status === 405 && code === "method_not_allowed")) return "off";
  if (code === "project_not_found" || code === "memory_read_forbidden" || code === "memory_project_scope") return "forget";
  if (code === "project_memory_off" || code === "project_archived" || code === "project_memory_unavailable") return "paused";
  if (status === 410) return reply.details.reason === "purged" ? "purged" : "reset";
  // An answer without a code is no answer from the memory routes: a proxy, an outage, or a cut connection.
  if (status >= 500 || status === 408 || status === 429 || code === "idempotency_in_progress" || !code) return "retry";
  return undefined;
}

/** What one op's send came to: an outcome for `settleOp`, or a state of the whole memory. */
export type MemorySendResult = { kind: "settle"; outcome: MemoryOpOutcome; pull?: true } | { kind: "scope"; scope: MemoryScope };

const REFUSED_FORBIDDEN = new Set(["memory_write_forbidden", "bot_read_only", "bots_policy_off"]);
const REFUSED_INVALID = new Set(["memory_invalid", "idempotency_key_reused", "if_match_required", "idempotency_key_required"]);
/** A revision from a receipt or refusal: a whole, safe, non-negative number, else none. */
const num = (value: unknown): number | undefined => (isRevision(value) ? value : undefined);

/** The write an answer is for: its kind, its note, the revision it was based on, and the project of its path. */
export interface MemoryWrite {
  kind: "create" | "edit" | "delete";
  noteId: string;
  base: number | null;
  projectId: string;
}

/**
 * Whether a success body is the receipt of `write`: the same note and project, and a revision past the base. A body
 * that is not changes nothing, like any malformed answer.
 */
function isReceiptOf(body: Record<string, unknown>, write: MemoryWrite): boolean {
  const revision = num(body.revision);
  if (revision === undefined || body.id !== write.noteId || body.projectId !== write.projectId) return false;
  return write.base === null ? revision >= 1 : revision > write.base;
}

/** The answer to a write, as an outcome. A 412 needs the note read again first (`afterMismatch`), so it is not here. */
export function writeResult(reply: MemoryReply, write: MemoryWrite): MemorySendResult | "mismatch" {
  const { status, code, details, data } = reply;
  const settle = (outcome: MemoryOpOutcome, pull?: true): MemorySendResult => ({ kind: "settle", outcome, ...(pull ? { pull } : {}) });
  if (status >= 200 && status < 300) {
    const noAnswer: MemorySendResult = { kind: "scope", scope: "retry" };
    if (!isObject(data) || !isReceiptOf(data, write)) return noAnswer;
    const revision = data.revision as number;
    // A replay carries the receipt: the note, the project, the revision and whether the write was a delete.
    // A create or edit whose note was deleted since never replays as a success: Gateway answers 409 `note_deleted`.
    if (data.replayed === true) {
      if (typeof data.deleted !== "boolean" || data.deleted !== (write.kind === "delete")) return noAnswer;
      return settle(write.kind === "delete" ? { kind: "deleted", revision } : { kind: "landed", revision });
    }
    // A first delete answers the whole tombstone; a first create or edit the whole note.
    if (write.kind === "delete") return isTombstone(data) ? settle({ kind: "deleted", revision }) : noAnswer;
    return isWireNote(data) ? settle({ kind: "saved", note: noteFromWire(data) }) : noAnswer;
  }
  if (status === 412 && code === "version_mismatch") return "mismatch";
  if (code === "note_deleted") return settle({ kind: "refused", reason: "deleted", ...deletedAt(num(details.revision)) });
  if (code === "note_exists") {
    // A create retried after its receipt expired: the note is there (it landed), or it landed and was deleted since.
    const revision = num(details.revision);
    if (details.deleted === true) return settle({ kind: "refused", reason: "deleted", ...deletedAt(revision) });
    return settle(revision === undefined ? { kind: "refused", reason: "invalid" } : { kind: "landed", revision });
  }
  if (code === "note_not_found") return settle({ kind: "refused", reason: "deleted" });
  if (code === "memory_generation_changed" || code === "memory_generation_required") return settle({ kind: "refused", reason: "purged" }, true);
  if (code && REFUSED_FORBIDDEN.has(code)) return settle({ kind: "refused", reason: "forbidden" });
  const scope = scopeOf(reply);
  if (scope) return { kind: "scope", scope };
  if (code && REFUSED_INVALID.has(code)) return settle({ kind: "refused", reason: "invalid" });
  return { kind: "scope", scope: "retry" };
}

const deletedAt = (revision: number | undefined) => (revision === undefined ? {} : { deletedAt: revision });

/**
 * After a 412, the note read again: its current state for review, or what the read says. Only `note_not_found` means
 * the note is gone; any other refusal is about the memory as a whole, and the op stays queued.
 */
export function afterMismatch(reply: MemoryReply): MemorySendResult {
  if (reply.status === 200) return isWireNote(reply.data) ? { kind: "settle", outcome: { kind: "refused", reason: "changed", current: noteFromWire(reply.data) } } : { kind: "scope", scope: "retry" };
  if (reply.code === "note_not_found") return { kind: "settle", outcome: { kind: "refused", reason: "deleted" } };
  return { kind: "scope", scope: scopeOf(reply) ?? "retry" };
}
