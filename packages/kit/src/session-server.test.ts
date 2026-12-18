import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { LinkError, LinkReplyError } from "./link/device-link";
import { classifyServerEnd, serverBackoffMs, SessionServerClient, type ServerSocket } from "./session-server";
import type { ServerSessionPage } from "./session-server-protocol";

class FakeSocket implements ServerSocket {
  readyState = 0;
  onopen: ((event: never) => void) | null = null;
  onerror: ((event: never) => void) | null = null;
  onclose: ((event: never) => void) | null = null;
  onmessage: ((event: never) => void) | null = null;
  sent: Record<string, unknown>[] = [];
  closedWith?: number;
  send(data: string) { this.sent.push(JSON.parse(data) as Record<string, unknown>); }
  close(code = 1000) {
    if (this.readyState === 3) return;
    this.readyState = 3;
    this.closedWith = code;
    this.onclose?.({ code } as never);
  }
  accept(hello: Record<string, unknown> = {}) {
    this.readyState = 1;
    this.onopen?.(undefined as never);
    this.receive({ type: "hello", serverTime: 1_000_000, features: [], computers: [{ computerId: "mac", name: "MacBook", online: true }], ...hello });
  }
  receive(message: Record<string, unknown>) { this.onmessage?.({ data: JSON.stringify(message) } as never); }
  refuse(status: number, retryAfter?: number) { this.onerror?.({ message: `bad response code ${status}`, ...(retryAfter ? { retryAfter } : {}) } as never); }
  drop(code = 1006) {
    this.readyState = 3;
    this.onclose?.({ code } as never);
  }
  of(type: string) { return this.sent.filter((message) => message.type === type); }
}

function setup(options: { requestMs?: number; recordConsent?: () => Promise<void>; listSessions?: (cursor?: string) => Promise<ServerSessionPage> } = {}) {
  const sockets: FakeSocket[] = [];
  const client = new SessionServerClient({
    open: () => {
      const socket = new FakeSocket();
      sockets.push(socket);
      return socket;
    },
    random: () => 0,
    ...options,
  });
  return { client, sockets, last: () => sockets.at(-1)! };
}

const flush = () => vi.advanceTimersByTimeAsync(0);

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

describe("the session server client", () => {
  it("serves once Gateway says hello, with the person's computers and their changes", async () => {
    const { client, last } = setup();
    client.start();
    await flush();
    expect(client.serves).toBe(false);
    last().accept();
    expect(client.state.kind).toBe("live");
    expect(client.serves).toBe(true);
    expect(client.computer("mac")).toMatchObject({ name: "MacBook", online: true });
    last().receive({ type: "computer", computerId: "mac", online: false });
    expect(client.computer("mac")).toMatchObject({ name: "MacBook", online: false });
    last().receive({ type: "thread", computerId: "mac", sessionId: "s1", lastSeq: 3, title: "Fix tests", updatedAt: 5 });
    last().receive({ type: "thread", computerId: "mac", sessionId: "s2", lastSeq: -1, updatedAt: 9 });
    expect(client.threads().map((thread) => thread.sessionId)).toEqual(["s2", "s1"]);
    expect(client.computerOf("s1")).toBe("mac");
  });

  it("connects when the app says it is in the foreground, with no start", async () => {
    const { client, sockets } = setup();
    client.setForeground(true);
    await flush();
    expect(sockets).toHaveLength(1);
    expect(client.state.kind).toBe("connecting");
    // Said again while it connects: still one socket.
    client.setForeground(true);
    await flush();
    expect(sockets).toHaveLength(1);
  });

  it("lists the sessions on each connect, every page, and drops one a full listing no longer has", async () => {
    const pages: Record<string, ServerSessionPage> = {
      first: { sessions: [{ computerId: "mac", sessionId: "s1", lastSeq: 3, updatedAt: 5 }], nextCursor: "c2" },
      c2: { sessions: [{ computerId: "mac", sessionId: "s2", lastSeq: 1, updatedAt: 4 }], nextCursor: null },
    };
    const listSessions = vi.fn(async (cursor?: string) => pages[cursor ?? "first"]!);
    const { client, last } = setup({ listSessions });
    client.start();
    await flush();
    last().accept();
    await flush();
    expect(listSessions.mock.calls.map(([cursor]) => cursor)).toEqual([undefined, "c2"]);
    expect(client.threads().map((thread) => thread.sessionId)).toEqual(["s1", "s2"]);
    expect(client.computerOf("s2")).toBe("mac");

    // s2 was deleted while the phone was away; s1 changed live while the list was read, and keeps the live word.
    let release!: () => void;
    const held = new Promise<void>((resolve) => { release = resolve; });
    pages.first = { sessions: [{ computerId: "mac", sessionId: "s1", lastSeq: 3, updatedAt: 5 }], nextCursor: null };
    listSessions.mockImplementationOnce(async () => { await held; return pages.first!; });
    const refreshed = client.refreshSessions();
    expect(client.refreshSessions()).toBe(refreshed);
    last().receive({ type: "thread", computerId: "mac", sessionId: "s1", lastSeq: 9, updatedAt: 8 });
    release();
    await refreshed;
    expect(client.threads().map((thread) => [thread.sessionId, thread.lastSeq])).toEqual([["s1", 9]]);
  });

  it("resumes every watch after a drop from the last event it delivered, and keeps serving meanwhile", async () => {
    const { client, sockets, last } = setup();
    client.start();
    await flush();
    last().accept();
    const seen: number[] = [];
    client.watch("mac", "s1", -1, { events: (events) => seen.push(...events.map((event) => event.seq)) });
    expect(last().of("watch")).toEqual([{ type: "watch", computerId: "mac", sessionId: "s1", after: -1 }]);
    last().receive({ type: "events", computerId: "mac", sessionId: "s1", events: [{ seq: 0 }, { seq: 1 }, { seq: 2 }] });
    last().drop();
    expect(client.state).toEqual({ kind: "retrying", inMs: 500 });
    expect(client.serves).toBe(true);
    await vi.advanceTimersByTimeAsync(500);
    expect(sockets).toHaveLength(2);
    last().accept();
    expect(last().of("watch")).toEqual([{ type: "watch", computerId: "mac", sessionId: "s1", after: 2 }]);
    last().receive({ type: "events", computerId: "mac", sessionId: "s1", events: [{ seq: 3 }] });
    expect(seen).toEqual([0, 1, 2, 3]);
  });

  it("asks again from its last event when Gateway says the watch lagged", async () => {
    const { client, last } = setup();
    client.start();
    await flush();
    last().accept();
    const errors: string[] = [];
    client.watch("mac", "s1", 4, { error: (code) => errors.push(code) });
    last().receive({ type: "events", computerId: "mac", sessionId: "s1", events: [{ seq: 5 }, { seq: 6 }] });
    last().receive({ type: "error", computerId: "mac", sessionId: "s1", code: "watch_lagged" });
    expect(last().of("watch").at(-1)).toEqual({ type: "watch", computerId: "mac", sessionId: "s1", after: 6 });
    expect(errors).toEqual([]);
    // Another code ends the watch: it is not asked for again on the next socket.
    last().receive({ type: "error", computerId: "mac", sessionId: "s1", code: "unknown_session" });
    expect(errors).toEqual(["unknown_session"]);
  });

  it("sends a command again under the same id after a drop, and settles it once", async () => {
    const { client, sockets, last } = setup();
    client.start();
    await flush();
    last().accept();
    const states: string[] = [];
    const { id, done } = client.command({ computerId: "mac", sessionId: "s1", action: { kind: "send", text: "hi" } }, (state) => states.push(state));
    last().receive({ type: "command.state", id, state: "queued" });
    last().drop();
    await vi.advanceTimersByTimeAsync(500);
    last().accept();
    const sent = sockets.flatMap((socket) => socket.of("command"));
    expect(sent).toHaveLength(2);
    expect(new Set(sent.map((message) => message.id))).toEqual(new Set([id]));
    // Gateway answers the resend with the stored state; a second final state changes nothing.
    last().receive({ type: "command.state", id, state: "claimed" });
    last().receive({ type: "command.state", id, state: "completed" });
    last().receive({ type: "command.state", id, state: "rejected", reason: "late" });
    await expect(done).resolves.toEqual({ state: "completed" });
    expect(states).toEqual(["queued", "claimed", "completed"]);
    // The same id while one waits is refused here, so it is never tracked twice.
    const again = client.command({ id: "same", computerId: "mac", sessionId: "s1", action: {} });
    await expect(client.command({ id: "same", computerId: "mac", sessionId: "s1", action: {} }).done).rejects.toThrow(/already waiting/);
    client.forget(again.id);
  });

  it("serves a cloud machine as a computer: its kind survives a change, and its session watches and steers by cm_ and cs_", async () => {
    const listSessions = vi.fn(async (): Promise<ServerSessionPage> => ({
      sessions: [{ computerId: "cm_01HZX", sessionId: "cs_01HZY", lastSeq: 4, status: "running", archived: false, updatedAt: 7, origin: { kind: "cloud", machineId: "cm_01HZX" } }],
      nextCursor: null,
    }));
    const { client, last } = setup({ listSessions });
    client.start();
    await flush();
    last().accept({ computers: [{ computerId: "mac", name: "MacBook", online: true }, { computerId: "cm_01HZX", name: "Cloud machine", online: true, kind: "cloud" }] });
    await flush();
    expect(client.computer("cm_01HZX")).toMatchObject({ online: true, kind: "cloud" });
    expect(client.computer("mac")?.kind).toBeUndefined();
    // A change that leaves the kind out keeps the one Gateway said before.
    last().receive({ type: "computer", computerId: "cm_01HZX", online: false });
    expect(client.computer("cm_01HZX")).toMatchObject({ name: "Cloud machine", online: false, kind: "cloud" });
    expect(client.computerOf("cs_01HZY")).toBe("cm_01HZX");

    const seen: number[] = [];
    client.watch("cm_01HZX", "cs_01HZY", -1, { events: (events) => seen.push(...events.map((event) => event.seq)) });
    expect(last().of("watch")).toEqual([{ type: "watch", computerId: "cm_01HZX", sessionId: "cs_01HZY", after: -1 }]);
    last().receive({ type: "events", computerId: "cm_01HZX", sessionId: "cs_01HZY", events: [{ seq: 0 }, { seq: 1 }] });
    expect(seen).toEqual([0, 1]);

    const sent = client.command({ computerId: "cm_01HZX", sessionId: "cs_01HZY", action: { kind: "send", text: "go on" } });
    expect(last().of("command")).toEqual([{ type: "command", id: sent.id, computerId: "cm_01HZX", sessionId: "cs_01HZY", action: { kind: "send", text: "go on" } }]);
    last().receive({ type: "command.state", id: sent.id, state: "completed" });
    await expect(sent.done).resolves.toEqual({ state: "completed" });
    const refused = client.command({ computerId: "cm_01HZX", sessionId: "cs_01HZY", action: { kind: "approve", requestId: "q1", decision: "allow" } });
    last().receive({ type: "command.state", id: refused.id, state: "rejected", reason: "no_pending_request" });
    await expect(refused.done).resolves.toEqual({ state: "rejected", reason: "no_pending_request" });
    // Gateway refuses a request to a cloud machine.
    const request = client.request("cm_01HZX", { kind: "describeProjects" }, { id: "r1" });
    last().receive({ type: "error", id: "r1", code: "session_server_invalid" });
    await expect(request).rejects.toBeInstanceOf(LinkReplyError);
  });

  it("answers a request with the computer's reply or its refusal", async () => {
    const { client, last } = setup();
    client.start();
    await flush();
    last().accept();
    const answered = client.request("mac", { kind: "describeProjects" }, { id: "r1" });
    const refused = client.request("mac", { kind: "describeProjects" }, { id: "r2" });
    expect(last().of("request").map((message) => message.computerId)).toEqual(["mac", "mac"]);
    last().receive({ type: "reply", id: "r1", reply: { ok: true } });
    last().receive({ type: "error", id: "r2", code: "refused", message: "No." });
    await expect(answered).resolves.toEqual({ ok: true });
    await expect(refused).rejects.toBeInstanceOf(LinkReplyError);
  });

  it("fails a request that ends with no reply at once, not at its timeout", async () => {
    const { client, last } = setup();
    client.start();
    await flush();
    last().accept();
    const expired = client.request("mac", { kind: "describeProjects" }, { id: "r1" });
    expired.catch(() => undefined);
    last().receive({ type: "command.state", id: "r1", state: "queued" });
    last().receive({ type: "command.state", id: "r1", state: "expired" });
    await expect(expired).rejects.toBeInstanceOf(LinkReplyError);
    await expect(expired).rejects.toMatchObject({ code: "expired" });

    // A rejected one may still carry the computer's reply, right after its state.
    const answered = client.request("mac", { kind: "describeProjects" }, { id: "r2" });
    last().receive({ type: "command.state", id: "r2", state: "rejected" });
    last().receive({ type: "reply", id: "r2", reply: { ok: false } });
    await expect(answered).resolves.toEqual({ ok: false });
    const rejected = client.request("mac", { kind: "describeProjects" }, { id: "r3" });
    rejected.catch(() => undefined);
    last().receive({ type: "command.state", id: "r3", state: "rejected", reason: "offline" });
    await vi.advanceTimersByTimeAsync(1000);
    await expect(rejected).rejects.toMatchObject({ code: "rejected", message: "offline" });
  });

  it("takes a deleted session off the list and ends its watch", async () => {
    const { client, last } = setup();
    client.start();
    await flush();
    last().accept();
    last().receive({ type: "thread", computerId: "mac", sessionId: "s1", lastSeq: 3, updatedAt: 5 });
    const errors: string[] = [];
    client.watch("mac", "s1", 3, { error: (code) => errors.push(code) });
    last().receive({ type: "thread", computerId: "mac", sessionId: "s1", lastSeq: -1, deleted: true });
    expect(client.threads()).toEqual([]);
    expect(client.computerOf("s1")).toBeUndefined();
    expect(errors).toEqual(["session_not_found"]);
  });

  it("keeps watching a session Gateway does not hold yet, and asks again once its row arrives", async () => {
    const { client, last } = setup();
    client.start();
    await flush();
    last().accept();
    const errors: string[] = [];
    const seen: number[] = [];
    client.watch("mac", "s1", -1, { error: (code) => errors.push(code), events: (fresh) => seen.push(...fresh.map((event) => event.seq)) });
    // Opened right after the phone started it, before the computer's first upload.
    last().receive({ type: "error", computerId: "mac", sessionId: "s1", code: "session_not_found" });
    expect(errors).toEqual([]);
    expect(last().of("watch")).toHaveLength(1);
    last().receive({ type: "thread", computerId: "mac", sessionId: "s1", lastSeq: 0, updatedAt: 5 });
    expect(last().of("watch")).toEqual([
      { type: "watch", computerId: "mac", sessionId: "s1", after: -1 },
      { type: "watch", computerId: "mac", sessionId: "s1", after: -1 },
    ]);
    last().receive({ type: "events", computerId: "mac", sessionId: "s1", events: [{ seq: 0 }] });
    expect(seen).toEqual([0]);
    // A deleted row still ends it.
    last().receive({ type: "thread", computerId: "mac", sessionId: "s1", lastSeq: -1, deleted: true });
    expect(errors).toEqual(["session_not_found"]);
  });

  it("asks again for a waiting watch when a listing names its session", async () => {
    const pages: ServerSessionPage[] = [];
    const { client, last } = setup({ listSessions: async () => pages.shift() ?? { sessions: [], nextCursor: null } });
    client.start();
    await flush();
    last().accept();
    await flush();
    client.watch("mac", "s1", -1, {});
    last().receive({ type: "error", computerId: "mac", sessionId: "s1", code: "session_not_found" });
    pages.push({ sessions: [{ computerId: "mac", sessionId: "s1", lastSeq: 0, updatedAt: 5 }], nextCursor: null });
    await client.refreshSessions();
    expect(last().of("watch")).toHaveLength(2);
  });

  it("falls back for an end-to-end organization: no retry, and what waits is refused with the reason", async () => {
    const { client, sockets, last } = setup();
    const errors: string[] = [];
    client.watch("mac", "s1", -1, { error: (code) => errors.push(code) });
    const waiting = client.request("mac", { kind: "describeProjects" });
    waiting.catch(() => undefined);
    client.start();
    await flush();
    last().refuse(409);
    await flush();
    expect(client.state).toEqual({ kind: "unavailable", reason: "end_to_end_org" });
    expect(client.serves).toBe(false);
    expect(errors).toEqual(["end_to_end_org"]);
    await expect(waiting).rejects.toMatchObject({ code: "end_to_end_org" });
    await expect(client.request("mac", {})).rejects.toBeInstanceOf(LinkError);
    await vi.advanceTimersByTimeAsync(120_000);
    expect(sockets).toHaveLength(1);
    // The foreground tries again: the organization may have changed its setting.
    client.setForeground(false);
    client.setForeground(true);
    await flush();
    expect(sockets).toHaveLength(2);
  });

  it("falls back when Gateway has no session store, and waits out a full Gateway", async () => {
    const off = setup();
    off.client.start();
    await flush();
    off.last().refuse(503);
    await flush();
    expect(off.client.state).toEqual({ kind: "unavailable", reason: "disabled" });

    const told = setup();
    told.client.start();
    await flush();
    told.last().accept();
    told.last().receive({ type: "error", code: "session_server_unavailable" });
    expect(told.client.state).toEqual({ kind: "unavailable", reason: "disabled" });
    expect(told.client.serves).toBe(false);

    const full = setup();
    full.client.start();
    await flush();
    full.last().refuse(503, 20);
    await flush();
    expect(full.client.state).toEqual({ kind: "retrying", inMs: 20_000 });
    await vi.advanceTimersByTimeAsync(19_999);
    expect(full.sockets).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(1);
    expect(full.sockets).toHaveLength(2);
  });

  it("stops when the phone's access ended", async () => {
    const { client, last } = setup();
    client.start();
    await flush();
    last().accept();
    last().receive({ type: "bye", reason: "revoked" });
    last().drop(1008);
    expect(client.state).toEqual({ kind: "stopped", reason: "revoked" });
  });

  it("stops, not revoked, while the device waits for an approval, and tries again in the next foreground", async () => {
    const { client, sockets, last } = setup();
    client.start();
    await flush();
    last().accept();
    last().receive({ type: "bye", reason: "device_approval_required" });
    last().drop(1008);
    expect(client.state).toEqual({ kind: "stopped", reason: "approval_required" });
    client.setForeground(false);
    client.setForeground(true);
    await flush();
    expect(sockets).toHaveLength(2);
  });

  it("records the device's consent once when Gateway has none, then tries again", async () => {
    const recordConsent = vi.fn(async () => undefined);
    const { client, sockets, last } = setup({ recordConsent });
    client.start();
    await flush();
    last().refuse(403);
    await flush();
    expect(recordConsent).toHaveBeenCalledTimes(1);
    expect(sockets).toHaveLength(2);
    // After a hello, a later refusal (here as a message) gets its one try again; two refusals in a row stop the client.
    last().accept();
    last().receive({ type: "error", code: "remote_control_not_enabled" });
    await flush();
    expect(recordConsent).toHaveBeenCalledTimes(2);
    expect(sockets).toHaveLength(3);
    last().refuse(403);
    await flush();
    expect(recordConsent).toHaveBeenCalledTimes(2);
    expect(client.state).toEqual({ kind: "stopped", reason: "forbidden" });
  });

  it("falls back when Gateway refuses to record consent for an end-to-end organization", async () => {
    const recordConsent = vi.fn(async () => { throw Object.assign(new Error("end to end"), { status: 409, code: "end_to_end_org" }); });
    const { client, sockets, last } = setup({ recordConsent });
    client.start();
    await flush();
    last().refuse(403);
    await flush();
    expect(recordConsent).toHaveBeenCalledTimes(1);
    expect(client.state).toEqual({ kind: "unavailable", reason: "end_to_end_org" });
    expect(sockets).toHaveLength(1);
  });

  it("moves to a replacement socket after a network change", async () => {
    const { client, sockets, last } = setup();
    client.start();
    await flush();
    last().accept();
    client.watch("mac", "s1", 7, {});
    const old = last();
    client.networkChanged();
    expect(old.of("ping")).toHaveLength(1);
    await flush();
    expect(sockets).toHaveLength(2);
    last().accept();
    expect(old.closedWith).toBe(1000);
    expect(client.state.kind).toBe("live");
    expect(last().of("watch")).toEqual([{ type: "watch", computerId: "mac", sessionId: "s1", after: 7 }]);
  });

  it("closes a socket that stays quiet, and opens another", async () => {
    const { client, sockets, last } = setup();
    client.start();
    await flush();
    last().accept();
    await vi.advanceTimersByTimeAsync(20_000);
    expect(last().of("ping")).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(25_000);
    expect(sockets[0]!.closedWith).toBe(4000);
    expect(client.state.kind).toBe("retrying");
  });

  it("answers Gateway's ping", async () => {
    const { client, last } = setup();
    client.start();
    await flush();
    last().accept();
    last().receive({ type: "ping", t: 42 });
    expect(last().of("pong")).toEqual([{ type: "pong", t: 42 }]);
  });
});

describe("the session server's reconnect rules", () => {
  it("doubles from 1 s to 30 s with jitter", () => {
    expect(serverBackoffMs(0, () => 1)).toBe(1000);
    expect(serverBackoffMs(0, () => 0)).toBe(500);
    expect(serverBackoffMs(3, () => 1)).toBe(8000);
    expect(serverBackoffMs(20, () => 1)).toBe(30_000);
  });

  it("reads each refusal", () => {
    expect(classifyServerEnd({ status: 401 })).toEqual({ stopped: "signed_out" });
    // A refused upgrade shows only its status: a 403 may mean Gateway has no record of the device's consent.
    expect(classifyServerEnd({ status: 403 })).toEqual({ stopped: "forbidden", notEnabled: true });
    expect(classifyServerEnd({ status: 404 })).toEqual({ unavailable: "not_served" });
    expect(classifyServerEnd({ status: 429 })).toEqual({ retryAfterMs: 30_000 });
    expect(classifyServerEnd({ code: 1012 })).toEqual({});
    expect(classifyServerEnd({ code: 1008 })).toEqual({ stopped: "signed_out" });
    // Gateway closes an end-to-end organization's socket with 1008 too: its `bye` says which.
    expect(classifyServerEnd({ code: 1008, bye: "end_to_end_org" })).toEqual({ unavailable: "end_to_end_org" });
    // A 409 that names the approval code is not an end-to-end organization.
    expect(classifyServerEnd({ status: 409, error: "device_approval_required" })).toEqual({ stopped: "approval_required" });
    expect(classifyServerEnd({ code: 1008, bye: "device_approval_required" })).toEqual({ stopped: "approval_required" });
    expect(classifyServerEnd({ status: 409 })).toEqual({ unavailable: "end_to_end_org" });
  });
});
