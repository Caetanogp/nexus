/**
 * Project memory's calls, for a client that keeps an offline copy (`project-memory-sync.ts`). Each call answers a value
 * or a `MemoryScope` and never throws for an answer or a dropped connection: the sync task decides what to do with it.
 * It never logs a note's text.
 */
import type { MemoryReset } from "./project-memory-outbox";
import type { MemoryOp, ProjectNote, ProjectNoteEvent } from "./project-memory-sync";
import { noteTitle } from "./project-memory-sync";
import {
  afterMismatch,
  eventFromWire,
  isChangesPage,
  isMemoryState,
  isSnapshotPage,
  noteFromWire,
  readReply,
  scopeOf,
  writeResult,
  type MemoryReply,
  type MemoryScope,
  type MemorySendResult,
  type WireMemoryState,
} from "./project-memory-wire";

/** One HTTP exchange with the client's credentials: the core client's `exchange`. */
export type MemoryExchange = (
  method: string,
  path: string,
  init?: { body?: unknown; idempotencyKey?: string; headers?: Record<string, string>; signal?: AbortSignal },
) => Promise<Response>;

/**
 * A value, or a state of the whole memory. A failed `reset` also names the generation its state read saw, when it saw
 * one: a generation other than the copy's is a purge, and the copy forgets its notes (`forgetPurged`) at once, before
 * it waits for a snapshot.
 */
export type MemoryAnswer<T> = { ok: true; value: T } | { ok: false; scope: MemoryScope; generation?: number };

/** Gateway's header that names the generation a write was made under. */
export const MEMORY_GENERATION_HEADER = "nexus-memory-generation";
const PAGE = 200;
/** A bound on pages read in one go, so a feed that never ends cannot hold the sync task forever. */
const MAX_PAGES = 500;

const memoryPath = (projectId: string) => `/v1/projects/${encodeURIComponent(projectId)}/memory`;
const query = (params: Record<string, string | number | undefined>) => {
  const entries = Object.entries(params).filter((entry): entry is [string, string | number] => entry[1] !== undefined);
  return entries.length ? `?${new URLSearchParams(entries.map(([key, value]) => [key, String(value)]))}` : "";
};

/** The changes after a cursor, every page, until caught up. */
export interface MemoryPull {
  events: ProjectNoteEvent[];
  cursor: string;
  generation: number;
}

export function createProjectMemoryClient(exchange: MemoryExchange) {
  async function ask(method: string, path: string, init?: Parameters<MemoryExchange>[2]): Promise<MemoryReply | undefined> {
    try {
      return await readReply(await exchange(method, path, init));
    } catch {
      return undefined;
    }
  }

  /** A read whose body must pass `valid`: a body that does not is no answer, and changes nothing. */
  async function read<T>(path: string, valid: (value: unknown) => value is T, signal?: AbortSignal): Promise<MemoryAnswer<T>> {
    const reply = await ask("GET", path, { signal });
    if (!reply) return { ok: false, scope: "retry" };
    const scope = scopeOf(reply);
    if (scope) return { ok: false, scope };
    if (reply.status !== 200 || !valid(reply.data)) return { ok: false, scope: "retry" };
    return { ok: true, value: reply.data };
  }

  /** The switch, the generation and the person's access. */
  const state = (projectId: string, signal?: AbortSignal) => read<WireMemoryState>(memoryPath(projectId), isMemoryState, signal);

  async function pullFrom(projectId: string, cursor: string, signal?: AbortSignal): Promise<MemoryAnswer<MemoryPull>> {
    const events: ProjectNoteEvent[] = [];
    let generation: number | undefined;
    for (let page = 0; page < MAX_PAGES; page++) {
      const answer = await read(`${memoryPath(projectId)}/changes${query({ cursor, limit: PAGE })}`, isChangesPage, signal);
      if (!answer.ok) return answer;
      // A generation that moves between pages is a purge: the pages do not belong together.
      if (generation !== undefined && answer.value.generation !== generation) return { ok: false, scope: "reset" };
      generation = answer.value.generation;
      events.push(...answer.value.changes.map(eventFromWire));
      cursor = answer.value.cursor;
      if (!answer.value.hasMore) return { ok: true, value: { events, cursor, generation } };
    }
    return { ok: false, scope: "retry" };
  }

  /**
   * A fresh start: the access, every snapshot page, and the changes after its cursor until caught up, for `applyReset`
   * to install in one write. A page from another generation starts nothing: the caller tries again. `onGeneration`
   * hears the generation its state read saw before any snapshot page is asked for, so a copy of another generation (a
   * purge) forgets its notes at once, not after a snapshot that may stall.
   */
  async function reset(projectId: string, signal?: AbortSignal, onGeneration?: (generation: number) => void): Promise<MemoryAnswer<MemoryReset>> {
    const now = await state(projectId, signal);
    if (!now.ok) return now;
    const { generation } = now.value;
    onGeneration?.(generation);
    const fail = (scope: MemoryScope): MemoryAnswer<MemoryReset> => ({ ok: false, scope, generation });
    if (!now.value.enabled) return fail("paused");
    const notes: ProjectNote[] = [];
    let pageToken: string | undefined;
    let cursor: string | undefined;
    for (let page = 0; page < MAX_PAGES; page++) {
      const answer = await read(`${memoryPath(projectId)}/snapshot${query({ limit: PAGE, pageToken })}`, isSnapshotPage, signal);
      if (!answer.ok) return fail(answer.scope);
      if (answer.value.generation !== generation) return fail("retry");
      notes.push(...answer.value.notes.map(noteFromWire));
      // Every page of one snapshot names the same head: a page with another cursor is not part of it.
      if (cursor !== undefined && answer.value.cursor !== cursor) return fail("retry");
      cursor = answer.value.cursor;
      pageToken = answer.value.nextPageToken ?? undefined;
      if (!pageToken) break;
    }
    if (pageToken || cursor === undefined) return fail("retry");
    const caughtUp = await pullFrom(projectId, cursor, signal);
    if (!caughtUp.ok) return fail(caughtUp.scope);
    if (caughtUp.value.generation !== generation) return fail("retry");
    return {
      ok: true,
      value: { generation: now.value.generation, canWrite: now.value.access.write, notes, cursor, changes: caughtUp.value.events, changesCursor: caughtUp.value.cursor },
    };
  }

  /**
   * Sends op `op` once, under its own key and generation, and says what came of it. A 412 reads the note again, so
   * review shows what is there now.
   */
  async function send(projectId: string, op: MemoryOp, signal?: AbortSignal): Promise<MemorySendResult> {
    const notePath = `${memoryPath(projectId)}/notes/${encodeURIComponent(op.noteId)}`;
    const headers: Record<string, string> = { [MEMORY_GENERATION_HEADER]: String(op.generation) };
    if (op.kind !== "create") {
      // The outbox fills a base before it lets an op go; one without a base cannot name what it changes.
      if (op.base === null) return { kind: "settle", outcome: { kind: "refused", reason: "invalid" } };
      headers["if-match"] = `"${op.base}"`;
    }
    const content = op.kind === "delete" ? undefined : { title: noteTitle(op.title, op.body), body: op.body, tags: op.tags };
    const reply =
      op.kind === "create"
        ? await ask("POST", `${memoryPath(projectId)}/notes`, { body: { id: op.noteId, ...content }, idempotencyKey: op.opId, headers, signal })
        : await ask(op.kind === "edit" ? "PUT" : "DELETE", notePath, { body: content, idempotencyKey: op.opId, headers, signal });
    if (!reply) return { kind: "scope", scope: "retry" };
    const result = writeResult(reply, { kind: op.kind, noteId: op.noteId, base: op.kind === "create" ? null : op.base, projectId });
    if (result !== "mismatch") return result;
    const current = await ask("GET", notePath, { signal });
    if (!current) return { kind: "scope", scope: "retry" };
    const found = afterMismatch(current);
    if (found.kind !== "settle" || found.outcome.kind !== "refused" || !found.outcome.current) return found;
    // The note read is of the generation the memory has now: a purge since the op was made makes it no note of the op's.
    const now = await state(projectId, signal);
    if (!now.ok) return { kind: "scope", scope: now.scope };
    return now.value.generation === op.generation ? found : { kind: "settle", outcome: { kind: "refused", reason: "purged" }, pull: true };
  }

  return { state, reset, pull: pullFrom, send };
}

export type ProjectMemoryClient = ReturnType<typeof createProjectMemoryClient>;
