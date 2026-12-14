// @vitest-environment happy-dom
import { CoreError, type CloudHistoryEventPage, type CoreClient, type Session, type SessionLifecycle } from "@nexus/kit";
import { act, createElement, useEffect } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

// A cloud session's screen reads only the events it does not hold yet, reads a resting session less often, and runs a
// refresh asked for during a read (after Send, Allow or Stop) right after that read. A session Gateway started follows
// Gateway's live stream while it is open, and polls only when the stream is not.

vi.mock("expo-router", () => ({ useFocusEffect: (effect: () => void) => useEffect(effect, [effect]) }));
vi.mock("react-native", () => ({ AppState: { currentState: "active", addEventListener: () => ({ remove: () => undefined }) } }));

const { ownerOf, useCloudSession } = await import("./use-cloud-session");
const { CLOUD_OFF } = await import("./cloud-off");

type Query = { after?: number; before?: number; limit?: number };
type Advanced = { sessionId: string; machineId: string; threadId: string; lastSeq: number };
type Handlers = { session?: (session: Session) => void; history?: (event: Advanced) => void };

/**
 * A Gateway with one session and its stored events, which the test adds to. `stream: "open"` follows a Gateway that has
 * the live stream; the default is an older Gateway, which answers it with a 404, so the screen polls as it always did.
 */
function gateway(state: Session["state"] = "running", { stream: streaming = "older" }: { stream?: "open" | "older" } = {}) {
  let stored: number[] = [];
  let hold: Promise<void> | undefined;
  let close: (() => void) | undefined;
  let handlers: Handlers | undefined;
  const streamAfters: number[] = [];
  /** The session as Gateway holds it now: a read answers with it. */
  const moved = (lifecycle: SessionLifecycle | null, updatedAt: string, at: Session["state"] = state) => ({ id: "cs_1", repo: "acme/app", title: "Fix it", state: at, ...(lifecycle ? { lifecycle } : {}), threadId: "t_1", updatedAt, machine: { id: "cm_1", state: "ready" } }) as unknown as Session;
  let current = moved(null, "2026-12-01T00:00:00Z");
  const core = {
    cloudSession: vi.fn(async () => { await hold; return current; }),
    streamSessionEvents: vi.fn((_id: string, after: number, on: Handlers, signal?: AbortSignal, onOpen?: () => void) => {
      streamAfters.push(after);
      if (streaming === "older") return Promise.reject(new CoreError(404, "no such endpoint", "not_found"));
      handlers = on;
      onOpen?.();
      // A live stream stays open until the screen leaves, the session ends, or the gateway drops it.
      return new Promise<"closed">((resolve) => { close = resolve; signal?.addEventListener("abort", () => resolve("closed")); });
    }),
    cloudHistoryEvents: vi.fn(async (machineId: string, threadId: string, query: Query): Promise<CloudHistoryEventPage> => {
      const limit = query.limit ?? 100;
      const picked = query.after !== undefined
        ? stored.filter((seq) => seq > query.after!).slice(0, limit)
        : stored.filter((seq) => seq < (query.before ?? Infinity)).slice(-limit);
      return {
        machineId, threadId, enabled: true, firstSeq: stored[0] ?? null, lastSeq: stored.at(-1) ?? null,
        events: picked.map((seq) => ({ seq, at: seq, body: null })),
      };
    }),
  };
  return {
    core: core as unknown as CoreClient & typeof core,
    add: (from: number, to: number) => { for (let seq = from; seq <= to; seq++) stored = [...stored, seq]; },
    hold: () => { let open!: () => void; hold = new Promise((resolve) => { open = resolve; }); return () => act(async () => { hold = undefined; open(); }); },
    /** The session as Gateway holds it now. */
    set: (next: Session) => { current = next; },
    /** A session with this lifecycle, changed at `updatedAt`. */
    moved,
    /** Gateway sends one event on the open stream. */
    announce: (kind: "session" | "history", value: Session | Advanced) => act(async () => {
      if (kind === "session") handlers?.session?.(value as Session);
      else handlers?.history?.(value as Advanced);
    }),
    /** Gateway announces each append, so a working turn sends many events at once. */
    burst: (from: number, to: number) => act(async () => {
      for (let lastSeq = from; lastSeq <= to; lastSeq++) handlers?.history?.({ sessionId: "cs_1", machineId: "cm_1", threadId: "t_1", lastSeq });
      for (let flush = 0; flush < 10; flush++) await Promise.resolve();
    }),
    /** Gateway drops the open stream, as it does when a copy drains. */
    drop: () => act(async () => { close?.(); close = undefined; await Promise.resolve(); }),
    streamAfters: () => streamAfters,
  };
}

let root: Root;
let shown: ReturnType<typeof useCloudSession>;
function Screen({ core }: { core: CoreClient }) {
  shown = useCloudSession(core, "cs_1");
  return null;
}
const render = (core: CoreClient) => act(async () => root.render(createElement(Screen, { core })));
const wait = (ms: number) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });
const queries = (core: { cloudHistoryEvents: { mock: { calls: unknown[][] } } }) => core.cloudHistoryEvents.mock.calls.map((call) => call[2]);
const seqs = () => shown.page?.events.map((event) => event.seq);

beforeEach(() => {
  vi.useFakeTimers();
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  root = createRoot(document.createElement("div"));
});
afterEach(async () => {
  await act(async () => root.unmount());
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

it("reads the latest page first, then only the events after the last one held", async () => {
  const { core, add } = gateway();
  add(1, 3);
  await render(core);
  expect(seqs()).toEqual([1, 2, 3]);
  add(4, 5);
  await wait(5_000);
  expect(queries(core)).toEqual([{ limit: 100 }, { after: 3, limit: 100 }]);
  expect(seqs()).toEqual([1, 2, 3, 4, 5]);
  // Nothing new: the shown page stays the same.
  const page = shown.page;
  await wait(5_000);
  expect(queries(core).at(-1)).toEqual({ after: 5, limit: 100 });
  expect(shown.page).toBe(page);
});

it("reads the latest page when more came than one page holds, and still shows earlier events", async () => {
  const { core, add } = gateway();
  add(1, 150);
  await render(core);
  expect(seqs()?.[0]).toBe(51);
  expect(shown.more).toBe(true);
  await act(async () => shown.loadEarlier());
  expect(queries(core).at(-1)).toEqual({ before: 51, limit: 100 });
  expect(seqs()).toHaveLength(150);
  expect(shown.more).toBe(false);

  add(151, 400);
  await wait(5_000);
  expect(queries(core).slice(-2)).toEqual([{ after: 150, limit: 100 }, { limit: 100 }]);
  expect(seqs()?.[0]).toBe(301);
  expect(seqs()?.at(-1)).toBe(400);
});

it("reads a session at rest every 30 seconds", async () => {
  const { core, add } = gateway("stopped");
  add(1, 2);
  await render(core);
  expect(core.cloudSession).toHaveBeenCalledTimes(1);
  await wait(5_000);
  expect(core.cloudSession).toHaveBeenCalledTimes(1);
  await wait(25_000);
  expect(core.cloudSession).toHaveBeenCalledTimes(2);
});

it("says a session Gateway does not hold here is not in this organization, and a missing route that cloud sessions are off", async () => {
  const { core } = gateway();
  core.cloudSession.mockRejectedValueOnce(new CoreError(404, "no such session", "not_found"));
  await render(core);
  expect(shown.row).toBeUndefined();
  expect(shown.missing).toBe(true);
  expect(shown.error).toBe("This session isn't in this organization.");

  core.cloudSession.mockRejectedValueOnce(new CoreError(404, "no such endpoint", "not_found"));
  await wait(5_000);
  expect(shown.missing).toBe(false);
  expect(shown.error).toBe(CLOUD_OFF);

  // Found again (after a switch to its organization): the screen shows it.
  await wait(5_000);
  expect(shown.missing).toBe(false);
  expect(shown.row?.sessionId).toBe("cs_1");
});

it("runs a refresh asked for during a read right after it", async () => {
  const { core, add, hold } = gateway();
  add(1, 2);
  const release = hold();
  await render(core);
  expect(core.cloudSession).toHaveBeenCalledTimes(1);
  add(3, 3);
  await act(async () => shown.refresh());
  expect(core.cloudSession).toHaveBeenCalledTimes(1);
  await release();
  expect(core.cloudSession).toHaveBeenCalledTimes(2);
  expect(seqs()).toEqual([1, 2, 3]);
});

it("shows the machine as asleep even when an older poll returns its ready state", async () => {
  const { core, hold } = gateway();
  await render(core);
  const machine = shown.session?.machine;
  if (!machine) throw new Error("The session has no machine.");
  const release = hold();
  await act(async () => shown.refresh());
  await act(async () => shown.applySleep({ ...machine, state: "stopping" }));
  expect(shown.row).toMatchObject({ asleep: true, live: false });

  await release();
  expect(shown.row).toMatchObject({ asleep: true, live: false });
});

it("finds a push's Gateway session by its machine's id first, and by the list only when that is not it", async () => {
  const signal = new AbortController().signal;
  const session = (id: string, machine: string, threadId = "t_1") => ({ id, threadId, machine: { id: machine } }) as unknown as Session;
  const core = {
    cloudSession: vi.fn(async (id: string) => { if (id === "cs_1") return session("cs_1", "cm_1"); throw new CoreError(404, "no such session", "not_found"); }),
    cloudSessions: vi.fn(async () => ({ sessions: [session("cs_9", "cm_desk")] })),
  };
  expect(await ownerOf(core, "cm_1", "t_1", signal)).toBe("cs_1");
  expect(core.cloudSessions).not.toHaveBeenCalled();
  // Another thread on that machine is not that session: the list says which one is, if any.
  expect(await ownerOf(core, "cm_1", "t_2", signal)).toBeNull();
  expect(await ownerOf(core, "cm_desk", undefined, signal)).toBe("cs_9");
  expect(core.cloudSessions).toHaveBeenCalledTimes(2);
});

it("follows Gateway's stream: a history event reads the new events, and no poll runs while it is open", async () => {
  const { core, add, announce, streamAfters } = gateway("running", { stream: "open" });
  add(1, 3);
  await render(core);
  expect(streamAfters()).toEqual([0]);
  expect(seqs()).toEqual([1, 2, 3]);
  const reads = core.cloudHistoryEvents.mock.calls.length;
  const sessionReads = core.cloudSession.mock.calls.length;

  add(4, 5);
  await announce("history", { sessionId: "cs_1", machineId: "cm_1", threadId: "t_1", lastSeq: 5 });
  expect(core.cloudHistoryEvents.mock.calls.length).toBe(reads + 1);
  expect(queries(core).at(-1)).toEqual({ after: 3, limit: 100 });
  expect(seqs()).toEqual([1, 2, 3, 4, 5]);

  // The stream keeps the screen fresh: ten seconds of the poll's five pass with no read.
  await wait(10_000);
  expect(core.cloudHistoryEvents.mock.calls.length).toBe(reads + 1);
  expect(core.cloudSession.mock.calls.length).toBe(sessionReads);
});

it("replaces the session when the stream says it moved, and only reads at rest once it ended", async () => {
  const { core, add, announce } = gateway("running", { stream: "open" });
  add(1, 1);
  await render(core);
  const reads = core.cloudHistoryEvents.mock.calls.length;
  await announce("session", { id: "cs_1", repo: "acme/app", title: "Fix it", state: "running", lifecycle: "needs-you", threadId: "t_1", updatedAt: "2026-12-01T00:02:00Z", machine: { id: "cm_1", state: "ready" } } as unknown as Session);
  expect(shown.session?.lifecycle).toBe("needs-you");
  expect(shown.row?.lifecycle).toBe("needs-you");
  await announce("session", { id: "cs_1", repo: "acme/app", title: "Fix it", state: "stopped", lifecycle: "stopped", threadId: "t_1", updatedAt: "2026-12-01T00:03:00Z", machine: { id: "cm_1", state: "sleeping" } } as unknown as Session);
  expect(shown.session?.lifecycle).toBe("stopped");
  // The screen reads a session at rest every 30 s, in case another app continues it; the stale read changes nothing.
  const sessionReads = core.cloudSession.mock.calls.length;
  await wait(30_000);
  expect(core.cloudSession.mock.calls.length - sessionReads).toBeLessThanOrEqual(2);
  expect(core.cloudHistoryEvents.mock.calls.length - reads).toBeLessThanOrEqual(2);
  expect(shown.session?.lifecycle).toBe("stopped");
});

it("polls when an older Gateway answers the stream with a 404, and never tries the stream again", async () => {
  const { core, add } = gateway("running", { stream: "older" });
  add(1, 2);
  await render(core);
  expect(core.streamSessionEvents).toHaveBeenCalledTimes(1);
  expect(core.cloudSession).toHaveBeenCalledTimes(1);
  add(3, 3);
  await wait(5_000);
  expect(core.cloudSession).toHaveBeenCalledTimes(2);
  expect(seqs()).toEqual([1, 2, 3]);
  await wait(15_000);
  expect(core.streamSessionEvents).toHaveBeenCalledTimes(1);
  expect(core.cloudSession).toHaveBeenCalledTimes(5);
});

it("reads the new events once for a burst of history events, one read at a time", async () => {
  const { core, add, burst } = gateway("running", { stream: "open" });
  add(1, 4);
  await render(core);
  const reads = core.cloudHistoryEvents.mock.calls.length;
  // Gateway announces each append, so one working turn sends many events in one tick.
  add(5, 30);
  await burst(5, 30);
  expect(core.cloudHistoryEvents.mock.calls.length).toBeLessThanOrEqual(reads + 2);
  expect(seqs()?.at(-1)).toBe(30);
  // The held page reaches the newest event, so a reconnect asks from there and not from an older page.
  expect(shown.page?.lastSeq).toBe(30);
});

it("keeps the newer session when a read that started before a stream event lands after it", async () => {
  const { core, add, hold, announce, set, moved, drop, streamAfters } = gateway("running", { stream: "open" });
  add(1, 1);
  await render(core);
  const release = hold();
  await act(async () => shown.refresh());
  await announce("session", moved("running", "2026-12-01T00:02:00Z"));
  expect(shown.session?.lifecycle).toBe("running");
  // The read answers with the session as it was before that event, and it had failed: it shows nothing and ends nothing.
  set(moved("failed", "2026-12-01T00:00:00Z", "failed"));
  await release();
  expect(shown.session?.lifecycle).toBe("running");
  await drop();
  await wait(1_000);
  expect(streamAfters()).toEqual([0, 1]);
});

it("follows a session that stopped again once a read shows it open", async () => {
  const { core, add, announce, set, moved, streamAfters } = gateway("running", { stream: "open" });
  add(1, 1);
  await render(core);
  expect(streamAfters()).toEqual([0]);
  await announce("session", moved("stopped", "2026-12-01T00:02:00Z", "stopped"));
  expect(shown.session?.lifecycle).toBe("stopped");
  await wait(30_000);
  expect(streamAfters()).toEqual([0]);
  // A message continues a stopped session: the next read shows it open, and its stream follows it again.
  set(moved("running", "2026-12-01T00:03:00Z"));
  await act(async () => shown.refresh());
  expect(streamAfters()).toEqual([0, 1]);
});

it("keeps a stream event over a read that started before it, when both have the same update time", async () => {
  const { core, add, hold, announce, set, moved } = gateway("running", { stream: "open" });
  add(1, 1);
  await render(core);
  const release = hold();
  await act(async () => shown.refresh());
  // A lifecycle moves without the session row, so the event keeps the row's update time.
  await announce("session", moved("needs-you", "2026-12-01T00:00:00Z"));
  set(moved("running", "2026-12-01T00:00:00Z"));
  await release();
  expect(shown.session?.lifecycle).toBe("needs-you");
});

it("reads a session that ended now and then, so it follows the session again when another app continues it", async () => {
  const { core, add, announce, set, moved, streamAfters } = gateway("running", { stream: "open" });
  add(1, 1);
  await render(core);
  const reads = core.cloudSession.mock.calls.length;
  await announce("session", moved("stopped", "2026-12-01T00:02:00Z", "stopped"));
  await wait(1_000);
  expect(core.cloudSession.mock.calls.length).toBeGreaterThan(reads);
  set(moved("running", "2026-12-01T00:03:00Z"));
  await wait(60_000);
  expect(shown.session?.lifecycle).toBe("running");
  expect(streamAfters().length).toBe(2);
});
