import type { createCoreClient } from "@nexus/kit";
import { compareSessions, createUnifiedHistory, originLabel, sessionKey, type UnifiedSession } from "@nexus/kit/session-history";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { serverRows, serverTitle, withMachineName, withServed } from "./server-sessions";
import { useSessionServer } from "./use-session-server";
import { useHeldThreads, useReader, useTitles, useUnconfirmedApprover } from "./code-reader";
import { accessOf, STATUS_WORDS, titleText, type TitleState } from "./code-sessions";
import { aheadDue } from "./drawer-groups";
import { hasRecoveryCode } from "./recovery-unlock";
import { visibleSessions } from "./team-sessions";
import { useHiddenAuthors } from "./use-hidden-authors";

export { sessionKey };
export type { UnifiedSession };
type Core = ReturnType<typeof createCoreClient>;
export function sessionHref(session: Pick<UnifiedSession, "id" | "source">) {
  return { pathname: "/session/[id]" as const, params: { id: session.id, source: session.source } };
}
export function sessionTitle(session: UnifiedSession, titles: Record<string, TitleState>): string {
  if (session.source === "chat") return session.chat.title || "Untitled";
  return titleText(session.thread.lastSeq === null ? "empty" : session.thread.keyVersion === null ? "local" : "sealed", titles[session.id]);
}
/** Where a session runs: "Chat", or its computer or cloud machine. */
export function sessionPlace(session: UnifiedSession, titles: Record<string, TitleState> = {}): string {
  if (session.source === "chat") return "Chat";
  const title = titles[session.id];
  return originLabel(title?.state === "open" ? title.title.origin ?? session.origin : session.origin);
}

/** Where a session runs and its state in words: "MacBook · Running". */
export function sessionDetail(session: UnifiedSession, titles: Record<string, TitleState> = {}): string {
  if (session.source === "chat") return "Chat";
  return [sessionPlace(session, titles), session.thread.status ? STATUS_WORDS[session.thread.status] : null].filter(Boolean).join(" · ");
}

/**
 * Each consumer owns its pager. Decrypted native titles stay in this client’s memory only. With `keep`, a refresh also
 * reads ahead for the computer sessions it matches past the first `limit` (`ahead`) when `aheadDue`, or now with
 * `refreshQuiet(true)`, and adds them once read; they stay until the next read ahead.
 */
export function useSessionHistory(core: Core, limit = 50, includeTeam = false, keep?: (session: UnifiedSession) => boolean) {
  const pager = useMemo(() => createUnifiedHistory(core, includeTeam), [core, includeTeam]);
  const [state, setState] = useState<{ owner: typeof pager; sessions: UnifiedSession[]; more: boolean; error?: string }>({ owner: pager, sessions: [], more: true });
  const active = state.owner === pager ? state : { owner: pager, sessions: [], more: true };
  const [loading, setLoading] = useState(false);
  const owner = useMemo(() => ({ pager, revision: 0, pending: false, aheadAt: -Infinity }), [pager]);
  const current = useRef(owner);
  current.current = owner;
  const load = useCallback(async (reset: boolean, quiet = false, readAhead = false) => {
    if (readAhead) owner.aheadAt = -Infinity;
    if (current.current !== owner || (owner.pending && (!reset || quiet))) return;
    const generation = reset ? ++owner.revision : owner.revision;
    if (reset) pager.reset();
    owner.pending = true;
    setLoading(true);
    try {
      const page = await pager.next({ limit });
      if (current.current !== owner || generation !== owner.revision) return;
      const listed = new Set(page.sessions.map(sessionKey));
      // Sessions read ahead last time stay until this read ahead replaces them, so they do not blink out.
      const aheadBefore = (session: UnifiedSession) => !!keep && keep(session) && !listed.has(sessionKey(session));
      setState((previous) => {
        const failed = new Set(page.errors.map(({ source }) => source));
        const retained = previous.owner !== pager ? [] : reset ? previous.sessions.filter((session) => (!includeTeam && failed.has(session.source)) || aheadBefore(session)) : previous.sessions;
        const sessions = [...new Map([...retained, ...page.sessions].map((session) => [sessionKey(session), session])).values()].sort(compareSessions);
        return { owner: pager, sessions, more: page.more, error: page.errors.map((error) => error.message).join("\n") || undefined };
      });
      if (!reset || !keep || page.errors.length || !aheadDue(owner.aheadAt, Date.now())) return;
      owner.aheadAt = Date.now();
      const found = await pager.ahead({ keep }).catch(() => undefined);
      if (!found || current.current !== owner || generation !== owner.revision) return;
      const ahead = new Set(found.map(sessionKey));
      setState((previous) => {
        if (previous.owner !== pager) return previous;
        const kept = previous.sessions.filter((session) => !aheadBefore(session) || ahead.has(sessionKey(session)));
        const sessions = [...new Map([...kept, ...found].map((session) => [sessionKey(session), session])).values()].sort(compareSessions);
        return { ...previous, sessions };
      });
    } catch (e) {
      if (current.current === owner && generation === owner.revision) setState((previous) => ({ ...(previous.owner === pager ? previous : { owner: pager, sessions: [], more: true }), error: e instanceof Error ? e.message : String(e) }));
    } finally {
      if (current.current === owner && generation === owner.revision) { owner.pending = false; setLoading(false); }
    }
  }, [pager, owner, limit, includeTeam]);
  // A hidden person's sessions leave the list at once (`team-sessions.ts`).
  const { hidden } = useHiddenAuthors();
  // Every session Gateway's session server holds, on any computer or cloud machine, with its title: none is locked.
  const served = useServedThreads();
  const sessions = useMemo(() => visibleSessions(withServed(active.sessions, served.rows), hidden), [active.sessions, served.rows, hidden]);
  const reader = useHistoryReader(core, sessions);
  const titles = useMemo(() => (served.rows.length ? { ...reader.titles, ...served.titles } : reader.titles), [reader.titles, served]);
  const { approver, recoveryCode } = reader;
  const remove = (session: Pick<UnifiedSession, "source" | "id">) => setState((previous) => previous.owner === pager ? { ...previous, sessions: previous.sessions.filter((row) => sessionKey(row) !== sessionKey(session)) } : previous);
  // `approver`: only while a computer session the server does not hold is listed, since only those lock.
  const locked = sessions.some((session) => session.source === "synced" && !served.titles[session.id]) ? approver : undefined;
  return { ...active, sessions, loading, titles, approver: locked, recoveryCode, remove, refresh: useCallback(() => { served.refresh(); void load(true); }, [load, served.refresh]), refreshQuiet: useCallback((readAhead = false) => { void load(true, true, readAhead); }, [load]), loadMore: () => active.more && void load(false) };
}

/** The sessions Gateway's session server holds, as list rows and their titles; none while it does not serve. */
function useServedThreads(): { rows: UnifiedSession[]; titles: Record<string, TitleState>; refresh: () => void } {
  const server = useSessionServer();
  const [revision, setRevision] = useState(0);
  useEffect(() => server?.connection.subscribe(() => setRevision((n) => n + 1)), [server]);
  // Pull-to-refresh reads the server's list again too: a session deleted while the socket was closed leaves it.
  const refresh = useCallback(() => { if (server?.connection.serves) void server.connection.refreshSessions().catch(() => undefined); }, [server]);
  return useMemo(() => {
    const connection = server?.connection;
    const computers = connection?.serves ? connection.computers() : [];
    const threads = connection?.serves ? connection.threads().map((thread) => withMachineName(thread, computers)) : [];
    return { rows: serverRows(threads, ""), titles: Object.fromEntries(threads.map((thread) => [thread.sessionId, serverTitle(thread)])), refresh };
    // `revision` says when the server's list changed.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [server, revision, refresh]);
}

/** Opens titles through the current account’s existing key cache. */
export function useHistoryTitles(core: Core, sessions: readonly UnifiedSession[]) {
  return useHistoryReader(core, sessions).titles;
}

/** The titles, and the unconfirmed approver that keeps every session locked (`useUnconfirmedApprover`). */
function useHistoryReader(core: Core, sessions: readonly UnifiedSession[]) {
  const reader = useReader(core);
  const ready = reader.state.kind === "ready" ? reader.state : undefined;
  const threads = useMemo(() => sessions.flatMap((s) => s.source === "synced" ? [s.thread] : []), [sessions]);
  const held = useHeldThreads(core, ready?.reader, threads);
  const approver = useUnconfirmedApprover(ready);
  const opened = useTitles(core, ready, threads, (thread) => accessOf(thread, held) === "sealed", held);
  // A thread this phone holds no copy for reads as `no-key` once the held set is known, so the drawer can fold it.
  const titles = useMemo(() => {
    if (!held) return opened;
    const unheld = threads.filter((thread) => accessOf(thread, held) === "no-key").map((thread) => [thread.threadId, { state: "no-key" } as const]);
    return { ...Object.fromEntries(unheld), ...opened } as Record<string, TitleState>;
  }, [opened, threads, held]);
  return { titles, approver, recoveryCode: !!ready && hasRecoveryCode(ready.devices) };
}
