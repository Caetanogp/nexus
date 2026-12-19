/**
 * Sessions from Gateway's session server, in the shapes the list and the reader already use: a summary as a
 * `SyncedThread`, its title as an open `TitleState`, its events as `OpenedEvent`s. Gateway holds them readable, so no
 * key is needed and none is "locked". A too-large event Gateway kept as a placeholder reads as a notice, never an error.
 *
 * Pure TypeScript with no React Native import, so vitest runs it.
 */
import type { SyncedStatus, SyncedThread } from "@nexus/kit";
import { readExecutionOrigin } from "@nexus/kit/computer-sessions";
import { compareSessions, sessionKey, type UnifiedSession } from "@nexus/kit/session-history";
import { isCloudComputer, omittedBytes, omittedText, type ServerComputer, type ServerThread } from "@nexus/kit/session-server-protocol";
import { type OpenedEvent, type PrivateThread, readLinkEvent } from "@nexus/kit/synced-sessions";
import type { TitleState } from "./code-sessions";

const STATUSES: readonly SyncedStatus[] = ["running", "completed", "interrupted", "error"];
const text = (value: unknown) => (typeof value === "string" ? value : "");

/** The session's private fields as its summary names them, for a title and for a placeholder's event. */
export function serverPrivateThread(thread: ServerThread): PrivateThread {
  let origin: PrivateThread["origin"];
  if (thread.origin !== undefined && thread.origin !== null) {
    try { origin = readExecutionOrigin(thread.origin); } catch { origin = { kind: "unknown" }; }
  }
  return { localId: "", title: text(thread.title), projectName: text(thread.projectName), projectPath: text(thread.projectPath), ...(origin ? { origin } : {}) };
}

/**
 * A summary as the list's and the header's thread. `personId` is the viewer's: the session server serves only the
 * person's own sessions. No key version: nothing is sealed for this phone.
 */
export function serverSyncedThread(thread: ServerThread, personId: string): SyncedThread {
  const updated = new Date(thread.updatedAt ?? 0).toISOString();
  const status = STATUSES.find((entry) => entry === thread.status) ?? null;
  return {
    threadId: thread.sessionId,
    personId,
    agent: typeof thread.agent === "string" ? thread.agent : null,
    model: typeof thread.model === "string" ? thread.model : null,
    status,
    totals: { inputTokens: 0, outputTokens: 0, cacheReadTokens: 0, cacheWriteTokens: 0, costUsd: "0" },
    lastSeq: thread.lastSeq >= 0 ? thread.lastSeq : null,
    keyVersion: null,
    lastEventAt: thread.lastSeq >= 0 ? updated : null,
    createdAt: updated,
    updatedAt: updated,
  };
}

/** The list's title of a session the server holds: open at once, from its summary. */
export function serverTitle(thread: ServerThread): TitleState {
  const { title, projectName, origin } = serverPrivateThread(thread);
  return { state: "open", title: { title, projectName, ...(origin ? { origin } : {}) } };
}

/** The sessions the server holds, as rows of the unified list (archived ones left out). */
export function serverRows(threads: readonly ServerThread[], personId: string): UnifiedSession[] {
  return threads.filter((thread) => !thread.archived).map((thread) => {
    const synced = serverSyncedThread(thread, personId);
    const origin = serverPrivateThread(thread).origin ?? { kind: "unknown" as const };
    return { source: "synced", id: thread.sessionId, updatedAt: synced.updatedAt, thread: synced, origin };
  });
}

/**
 * The list's rows with the server's: a session both list once, as the server's row (readable, never locked). The
 * newest first, as `compareSessions` orders them.
 */
export function withServed(rows: readonly UnifiedSession[], served: readonly UnifiedSession[]): UnifiedSession[] {
  if (!served.length) return rows as UnifiedSession[];
  const byKey = new Map(rows.map((row) => [sessionKey(row), row]));
  for (const row of served) byKey.set(sessionKey(row), row);
  return [...byKey.values()].sort(compareSessions);
}

/**
 * A cloud session's summary with its machine's name in its origin, as Gateway names the machine among the person's
 * computers (`kind: "cloud"`). The list then says "Cloud · name", and groups by machine as it groups computers.
 */
export function withMachineName(thread: ServerThread, computers: readonly ServerComputer[]): ServerThread {
  const origin = thread.origin as { kind?: unknown; machineId?: unknown; name?: unknown } | undefined;
  if (!origin || origin.kind !== "cloud" || typeof origin.name === "string") return thread;
  const name = computers.find((computer) => computer.computerId === thread.computerId && isCloudComputer(computer))?.name;
  return name ? { ...thread, origin: { ...origin, name } } : thread;
}

/**
 * What the session server serves of the person's cloud sessions. `all`: Gateway names a cloud machine among the
 * computers, so it serves every cloud session, and the separate cloud list is not read. `sessionIds`: the cloud and
 * computer sessions it lists now.
 */
export interface ServedCloud {
  all: boolean;
  sessionIds: ReadonlySet<string>;
}

export const NOTHING_SERVED: ServedCloud = { all: false, sessionIds: new Set() };

export function servedCloud(serves: boolean, computers: readonly ServerComputer[], threads: readonly ServerThread[]): ServedCloud {
  if (!serves) return NOTHING_SERVED;
  return { all: computers.some(isCloudComputer), sessionIds: new Set(threads.map((thread) => thread.sessionId)) };
}

/**
 * The cloud list's rows the session server does not serve: none once it serves every cloud session, else those it
 * does not list. A session shows once, in the served list, and opens on the served screen.
 */
export function unservedCloudRows<Row extends { sessionId: string | null }>(rows: readonly Row[], served: ServedCloud): Row[] {
  if (served.all) return [];
  if (!served.sessionIds.size) return rows as Row[];
  return rows.filter((row) => !row.sessionId || !served.sessionIds.has(row.sessionId));
}

/** An event from the server, opened; a placeholder becomes a notice that says how large the event was. */
export function openServerEvent(event: Record<string, unknown> & { seq: number }, thread: PrivateThread): OpenedEvent {
  const bytes = omittedBytes(event);
  if (bytes !== undefined) {
    const at = typeof event.at === "number" ? event.at : 0;
    return { state: "open", seq: event.seq, at, thread, event: { kind: "notice", text: omittedText(bytes) } };
  }
  return readLinkEvent(event);
}
