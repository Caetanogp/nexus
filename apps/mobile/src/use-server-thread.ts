/**
 * One session read from Gateway's session server, as the reader's `ThreadView`: its last 100 events and then its live
 * ones on one watch, earlier pages on request, its summary from Gateway. No key copy and no "Locked session": Gateway
 * holds the session readable for the person's own devices. Commands go through the session server too (`linked`).
 * A drop resumes the watch from the last event held (the kit's client), so the reader sees no gap.
 */
import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { CoreError } from "@nexus/kit";
import { SESSION_NOT_FOUND } from "@nexus/kit/session-server-protocol";
import type { OpenedEvent } from "@nexus/kit/synced-sessions";
import type { ThreadView } from "./code-reader";
import { mergeEvents } from "./code-sessions";
import { openServerEvent, serverPrivateThread, serverSyncedThread } from "./server-sessions";
import type { SessionServer } from "./use-session-server";

/** Events per page: a session opens on its last 100 and pages back 100 at a time. */
const PAGE = 100;

/** `served`: the session server and the computer it names for the session; `undefined` reads nothing. */
export function useServerThread(served: { server: SessionServer; computerId: string } | undefined, threadId: string): ThreadView | undefined {
  const connection = served?.server.connection;
  const computerId = served?.computerId;
  const summary = useSyncExternalStore(
    (listener) => (connection ? connection.subscribe(listener) : () => {}),
    () => (connection && computerId ? connection.thread(computerId, threadId) : undefined),
    () => undefined,
  );
  const live = useSyncExternalStore(
    (listener) => (connection ? connection.subscribe(listener) : () => {}),
    () => connection?.state.kind === "live",
    () => false,
  );
  const [events, setEvents] = useState<OpenedEvent[]>([]);
  const [failure, setFailure] = useState<{ code: string; message: string }>();
  const [loadingOlder, setLoadingOlder] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const first = useRef<number | undefined>(undefined);
  const fallback = useRef(summary);
  fallback.current = summary;

  useEffect(() => {
    if (!connection || !computerId) return;
    setEvents([]);
    setFailure(undefined);
    first.current = undefined;
    const held = connection.thread(computerId, threadId);
    // The last page, then live: the watch sends what Gateway holds after `after`.
    const after = held ? Math.max(-1, held.lastSeq - PAGE) : -1;
    return connection.watch(computerId, threadId, after, {
      events: (fresh) => {
        const thread = fallback.current ? serverPrivateThread(fallback.current) : { localId: "", title: "", projectName: "", projectPath: "" };
        const opened = fresh.map((event) => openServerEvent(event, thread));
        const lowest = opened[0]?.seq;
        if (lowest !== undefined && (first.current === undefined || lowest < first.current)) first.current = lowest;
        setEvents((current) => mergeEvents(current, opened));
      },
      error: (code, message) => setFailure({ code, message }),
    });
  }, [connection, computerId, threadId, attempt]);

  const loadOlder = useCallback(() => {
    const before = first.current;
    if (!served || !computerId || before === undefined || before <= 0 || loadingOlder) return;
    setLoadingOlder(true);
    const { server } = served;
    server.proof()
      .then((proof) => server.core.serverSessionEvents(proof, computerId, threadId, { before, limit: PAGE }))
      .then((page) => {
        const thread = fallback.current ? serverPrivateThread(fallback.current) : { localId: "", title: "", projectName: "", projectPath: "" };
        const opened = page.events.map((event) => openServerEvent(event, thread));
        first.current = opened[0]?.seq ?? before;
        setEvents((current) => mergeEvents(opened, current));
      })
      .catch((error: unknown) => {
        const message = error instanceof Error ? error.message : String(error);
        // The events read answers 404 `session_not_found` once Gateway deleted the session.
        setFailure({ code: error instanceof CoreError && error.code === SESSION_NOT_FOUND ? SESSION_NOT_FOUND : "error", message });
      })
      .finally(() => setLoadingOlder(false));
  }, [served, computerId, threadId, loadingOlder]);

  const retry = useCallback(() => setAttempt((n) => n + 1), []);
  const thread = useMemo(() => (summary ? serverSyncedThread(summary, "") : undefined), [summary]);
  if (!connection || !computerId) return undefined;
  const ended = failure && failure.code !== "error";
  // Gateway deletes a session with its events: a watch or a read then ends with `session_not_found`.
  const gone = failure?.code === SESSION_NOT_FOUND;
  return {
    ...(thread ? { thread } : {}),
    events,
    more: (first.current ?? 0) > 0,
    live: live ? "live" : "reconnecting",
    deleted: gone,
    missing: !!ended && !gone,
    ...(failure && !ended ? { error: failure.message } : {}),
    loadingOlder,
    loadOlder,
    keyHeld: true,
    computerId,
    linked: true,
    retry,
  };
}
