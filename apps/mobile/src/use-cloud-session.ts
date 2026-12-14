import { CoreError, type CloudHistoryEventPage, type CloudMachine, type CoreClient, type Session } from "@nexus/kit";
import { useFocusEffect } from "expo-router";
import { useCallback, useRef, useState } from "react";
import { AppState } from "react-native";
import { cloudError, cloudResting, cloudRows, historyAfter, nextHistory, sessionMissing, type CloudRow } from "./cloud-sessions";

const PAGE_SIZE = 100;
const POLL_MS = 5_000;
/** How often a session at rest is read: stopped, failed or asleep, only a message wakes it. */
const REST_POLL_MS = 30_000;
/** How long to wait before opening a dropped stream again: 1 s, 2 s, 5 s, then 10 s. */
const STREAM_BACKOFF_MS = [1_000, 2_000, 5_000, 10_000];
/** A stream open at least this long counts as working: its next drop starts the backoff again. */
const STREAM_SETTLED_MS = 10_000;

const holds = (session: Session, machineId: string, thread?: string) =>
  session.agent !== "desktop" && session.machine?.id === machineId && (!thread || session.threadId === thread);

/**
 * A session that no longer changes: Gateway ends its stream, and the screen waits for a read or an event that shows the
 * session open again, as a message continues a stopped one.
 */
const ended = (session: Pick<Session, "lifecycle">) => session.lifecycle === "failed" || session.lifecycle === "stopped";

/**
 * The session Gateway started on machine `machineId` (a push names the machine), or null for a desktop session's machine.
 * A Gateway session's machine shares its id's tail (`cs_x` runs on `cm_x`), so that one session is read first; the list
 * is the fallback.
 */
export async function ownerOf(core: Pick<CoreClient, "cloudSession" | "cloudSessions">, machineId: string, thread: string | undefined, signal: AbortSignal): Promise<string | null> {
  if (machineId.startsWith("cm_")) {
    const guess = await core.cloudSession(`cs_${machineId.slice(3)}`, signal).catch(() => undefined);
    if (guess && holds(guess, machineId, thread)) return guess.id;
  }
  const sessions = await core.cloudSessions({}, signal).then(({ sessions }) => sessions, () => []);
  return sessions.find((session) => holds(session, machineId, thread))?.id ?? null;
}

/**
 * One cloud session. A session Gateway started (`cs_…`) follows Gateway's live stream while its screen is in front and
 * the app is active: a `history` event reads the new events, and a `session` event replaces the session. Its poll runs
 * only while the stream is not open, which is also how an older Gateway (a 404 on the stream) is read: every 5 seconds,
 * or every 30 while it rests. A desktop session's machine (`cm_…`) polls as it always did. After the first read, a read
 * asks only for the events after the last one held. `thread` names a desktop machine's thread.
 * `row` is what the list says of it: where it runs, and whether its machine is up.
 */
export function useCloudSession(core: CoreClient, id: string, thread?: string) {
  const [session, setSession] = useState<Session>();
  const [machine, setMachine] = useState<CloudMachine>();
  const [error, setError] = useState("");
  // Gateway does not hold this session in the signed-in organization: a push or a switch brought it from another one.
  const [missing, setMissing] = useState(false);
  const [page, setPage] = useState<CloudHistoryEventPage>();
  const [historyError, setHistoryError] = useState("");
  const [loadingEarlier, setLoadingEarlier] = useState(false);
  const [pollCount, setPollCount] = useState(0);
  const machineRevision = useRef(0);
  const request = useRef<AbortController | undefined>(undefined);
  const refreshNow = useRef<() => void>(() => undefined);
  // Follows the session again once it is open after it stopped: set while the screen is in front.
  const followNow = useRef<() => void>(() => undefined);
  // The page shown, for the next read's `after`. Set with the page, so a read right after another sees it.
  const held = useRef<CloudHistoryEventPage | undefined>(undefined);
  // The session shown, and when Gateway last changed it: a read that started before a stream event keeps that event.
  const shown = useRef<Session | undefined>(undefined);
  // Counts the stream's session events. A read that started before one of them answers an older session.
  const streamed = useRef(0);
  // A history read is in flight: an announcement that comes during it asks for one more read after it.
  const reading = useRef(false);
  const asking = useRef<{ signal: AbortSignal; machineId: string | null; threadId: string | null } | undefined>(undefined);
  // A push names a machine and its thread. When Gateway started that session, it is read as the session (`cs_…`), so a
  // message goes through Gateway's route; `owner` is looked for once.
  const owner = useRef<string | null | undefined>(id.startsWith("cs_") ? id : undefined);
  const [ownerId, setOwnerId] = useState<string | null | undefined>(owner.current);
  const byMachine = !ownerId;
  // Gateway said the session failed or stopped: nothing new comes. A read or an event that shows it open follows it again.
  const over = useRef(false);
  // The stream follows a session Gateway started. A desktop session's machine has none.
  const canStream = id.startsWith("cs_");

  /**
   * Shows a session unless a newer one is already shown. A read passes the stream count it saw when it started: a
   * stream event since then is newer, even with the same `updatedAt`, because a lifecycle moves without the row. Follows
   * the session again when a read or an event shows it open after it ended.
   */
  const showSession = useCallback((next: Session, readFrom?: number) => {
    const last = shown.current;
    if (readFrom !== undefined && readFrom !== streamed.current) return false;
    if (last && Date.parse(next.updatedAt) < Date.parse(last.updatedAt)) return false;
    shown.current = next;
    setSession(next);
    setMachine(next.machine ?? undefined);
    const endedBefore = over.current;
    over.current = ended(next);
    if (endedBefore && !over.current) followNow.current();
    return true;
  }, []);

  const showHistory = (next: CloudHistoryEventPage | undefined) => {
    held.current = next;
    setPage(next);
  };
  const updateHistory = (next: CloudHistoryEventPage, earlier = false) => showHistory(nextHistory(held.current, next, earlier));

  /** The machine's thread: the one named, else the machine's session, else its most recent thread with history. */
  const threadOf = async (found: CloudMachine, signal: AbortSignal) => {
    if (thread) return thread;
    if (found.sessionId) return found.sessionId;
    const { threads } = await core.cloudHistoryThreads(found.id, signal);
    return threads[0]?.threadId ?? null;
  };

  /** Reads the events of `machineId`'s thread `threadId` that the screen does not hold yet. */
  const readEvents = async (signal: AbortSignal, machineId: string | null, threadId: string | null) => {
    if (!machineId || !threadId) { showHistory(undefined); return; }
    try {
      const after = historyAfter(held.current, machineId, threadId);
      let latest = await core.cloudHistoryEvents(machineId, threadId, after === undefined ? { limit: PAGE_SIZE } : { after, limit: PAGE_SIZE }, signal);
      // More came than one page holds: the latest page takes the held events' place.
      if (!signal.aborted && after !== undefined && latest.lastSeq !== null && (latest.events.at(-1)?.seq ?? after) !== latest.lastSeq) {
        latest = await core.cloudHistoryEvents(machineId, threadId, { limit: PAGE_SIZE }, signal);
      }
      if (!signal.aborted) { updateHistory(latest); setHistoryError(""); }
    } catch (error) {
      if (signal.aborted) return;
      if (error instanceof CoreError && (error.status === 403 || error.status === 404)) showHistory(undefined);
      setHistoryError(cloudError(error, "session"));
    }
  };

  /**
   * Reads the new events, one read at a time: Gateway announces each append, so a working turn asks many times in a
   * tick. A request that comes during a read runs after it, as the poll does.
   */
  const readHistory = useCallback(async (signal: AbortSignal, machineId: string | null, threadId: string | null) => {
    asking.current = { signal, machineId, threadId };
    if (reading.current) return;
    reading.current = true;
    try {
      while (asking.current) {
        const ask = asking.current;
        asking.current = undefined;
        if (!ask.signal.aborted) await readEvents(ask.signal, ask.machineId, ask.threadId);
      }
    } finally { reading.current = false; }
  }, [core]);

  /** Reads the session and its new events. Resolves whether the session rests. */
  const read = useCallback(async (signal: AbortSignal): Promise<boolean> => {
    const revision = machineRevision.current;
    let resting = false;
    try {
      let machineId: string | null;
      let threadId: string | null;
      if (owner.current === undefined) {
        owner.current = await ownerOf(core, id, thread, signal);
        if (signal.aborted) return false;
        setOwnerId(owner.current);
      }
      if (!owner.current) {
        const found = await core.cloudMachine(id, signal);
        if (signal.aborted || machineRevision.current !== revision) return false;
        setMachine(found);
        resting = cloudResting(undefined, found);
        machineId = found.id;
        threadId = await threadOf(found, signal);
      } else {
        const from = streamed.current;
        const found = await core.cloudSession(owner.current, signal);
        if (signal.aborted || machineRevision.current !== revision) return false;
        const now = showSession(found, from) ? found : shown.current ?? found;
        resting = cloudResting(now, now.machine);
        machineId = found.machine?.id ?? null;
        threadId = found.threadId;
      }
      if (signal.aborted) return false;
      setError("");
      setMissing(false);
      await readHistory(signal, machineId, threadId);
    } catch (error) {
      if (signal.aborted || machineRevision.current !== revision) return false;
      if (error instanceof CoreError && (error.status === 403 || error.status === 404)) { setSession(undefined); setMachine(undefined); showHistory(undefined); }
      setMissing(sessionMissing(error));
      setError(cloudError(error, "session"));
    }
    return resting;
  }, [core, id, thread, readHistory, showSession]);

  const refresh = useCallback(() => refreshNow.current(), []);

  const applySleep = (slept: CloudMachine) => {
    // A read that started before the sleep can still have the machine's old state.
    machineRevision.current += 1;
    if (byMachine) setMachine(slept);
    else if (shown.current?.machine?.id === slept.id) {
      // The next read or stream event compares against the shown session, so it holds the slept machine too.
      shown.current = { ...shown.current, machine: slept };
      setSession(shown.current);
      setMachine(slept);
    }
  };

  useFocusEffect(useCallback(() => {
    const controller = new AbortController();
    request.current = controller;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let running = false;
    let again = false;
    // The stream is open: its events keep the screen fresh, and the poll waits.
    let streaming = false;
    // An older Gateway answers the stream with a 404: this screen polls for the rest of its life.
    let pollOnly = false;
    let stream: AbortController | undefined;
    let retry: ReturnType<typeof setTimeout> | undefined;
    let step = 0;
    const active = () => !controller.signal.aborted && AppState.currentState === "active";

    /** One read, then the next one after the poll's delay. A refresh asked for during a read runs right after it. */
    const poll = async () => {
      if (!active()) return;
      if (running) { again = true; return; }
      clearTimeout(timer);
      timer = undefined;
      running = true;
      let resting = false;
      try { resting = await read(controller.signal); }
      finally {
        if (!controller.signal.aborted && AppState.currentState === "active") setPollCount((count) => count + 1);
        running = false;
        if (again) { again = false; void poll(); }
        else if (active() && !streaming) timer = setTimeout(() => void poll(), resting ? REST_POLL_MS : POLL_MS);
      }
    };

    /** Reads now, or right after the read in flight. */
    const readNow = () => {
      if (active() && !streaming && !running && timer === undefined) void poll();
      else if (active() && !streaming && running) again = true;
    };

    /** The last event held of the session's thread, which is where its stream starts. */
    const streamAfter = () => {
      const last = held.current;
      return last?.lastSeq ?? 0;
    };

    /** Follows the session's stream until it ends, the app leaves, or Gateway says the session ended. */
    const follow = async () => {
      clearTimeout(retry);
      retry = undefined;
      if (!active() || streaming || pollOnly || over.current || stream) return;
      const stop = new AbortController();
      stream = stop;
      const onAbort = () => stop.abort();
      controller.signal.addEventListener("abort", onAbort);
      let openedAt: number | undefined;
      try {
        await core.streamSessionEvents(id, streamAfter(), {
          session: (next) => {
            if (stop.signal.aborted) return;
            streamed.current += 1;
            const applied = showSession(next);
            setError("");
            setMissing(false);
            // Gateway ends the stream of a session that failed or stopped; the screen stays on its last words.
            if (applied && ended(next)) stop.abort();
          },
          history: (advanced) => { if (!stop.signal.aborted) void readHistory(stop.signal, advanced.machineId, advanced.threadId); },
        }, stop.signal, () => {
          openedAt = Date.now();
          streaming = true;
          clearTimeout(timer);
          timer = undefined;
        });
      } catch (error) {
        if (!stop.signal.aborted && error instanceof CoreError && error.status === 404) pollOnly = true;
      } finally {
        controller.signal.removeEventListener("abort", onAbort);
        stream = undefined;
        streaming = false;
      }
      // A stream that was open cleared the poll's timer, so its drop reads once now. One that failed before it
      // opened leaves the poll running, and the poll reads as it did.
      const opened = openedAt;
      if (!active() || pollOnly) { if (active() && opened !== undefined) readNow(); return; }
      if (over.current) { readNow(); return; }
      if (opened !== undefined) {
        readNow();
        // A stream that worked starts its next backoff at 1 s again.
        if (Date.now() - opened >= STREAM_SETTLED_MS) step = 0;
      }
      const wait = STREAM_BACKOFF_MS[Math.min(step, STREAM_BACKOFF_MS.length - 1)];
      step += 1;
      retry = setTimeout(() => void follow(), wait);
    };

    refreshNow.current = () => { void poll(); };
    followNow.current = () => { void follow(); };
    void poll();
    if (canStream) void follow();
    const listener = AppState.addEventListener("change", () => {
      if (AppState.currentState === "active") { void poll(); void follow(); }
      else { clearTimeout(timer); timer = undefined; clearTimeout(retry); stream?.abort(); }
    });
    return () => { controller.abort(); clearTimeout(timer); clearTimeout(retry); listener.remove(); followNow.current = () => undefined; };
  }, [read, readHistory, showSession, core, id, canStream]));

  const before = page?.events[0]?.seq;
  const more = before !== undefined && page?.firstSeq != null && before > page.firstSeq;
  const loadEarlier = async () => {
    const signal = request.current?.signal;
    if (!more || loadingEarlier || !page || !signal || signal.aborted) return;
    setLoadingEarlier(true);
    try {
      const older = await core.cloudHistoryEvents(page.machineId, page.threadId, { before, limit: PAGE_SIZE }, signal);
      if (!signal.aborted) { updateHistory(older, true); setHistoryError(""); }
    } catch (error) {
      if (!signal.aborted) {
        if (error instanceof CoreError && (error.status === 403 || error.status === 404)) showHistory(undefined);
        setHistoryError(cloudError(error, "session"));
      }
    } finally { setLoadingEarlier(false); }
  };

  const found = byMachine ? machine : session;
  const base = found ? (byMachine ? cloudRows([], [{ ...machine!, sessionId: machine!.sessionId ?? page?.threadId ?? null }])[0] : cloudRows([session!], [])[0]) : undefined;
  // The thread the history was read from is the one the person steers.
  const row: CloudRow | undefined = base ? { ...base, threadId: page?.threadId ?? base.threadId, machineId: page?.machineId ?? base.machineId } : undefined;
  return { session, machine, row, error, missing, page, historyError, more, loadingEarlier, loadEarlier, refresh, pollCount, applySleep };
}
