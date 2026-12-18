import { afterEach, describe, expect, it, vi } from "vitest";
import {
  cloudFileProblem, openCloudRelay, relayApprove, relayChangedTurns, relayChanges, relayCloseSideChat, relayCommit,
  relayDiff, relayDiffTargets, RelayError, relayGitState, relayPullRequest, relayRename, relayReserveSleep, relaySend, relaySendFiles,
  relaySideChats, relayStartSideChat, relayStop, relayTaskOutput, relayTaskStop, relayThreadEvents, type CloudRelay,
  type RelaySocket,
} from "./cloud-relay";
import { createCoreClient } from "./core-client";

/** A socket the test drives: what the client sent, and the host's side as calls. */
class FakeSocket implements RelaySocket {
  readyState = 0;
  sent: unknown[] = [];
  closed = false;
  onopen: ((event: never) => void) | null = null;
  onerror: ((event: never) => void) | null = null;
  onclose: ((event: never) => void) | null = null;
  onmessage: ((event: never) => void) | null = null;
  send(data: string) { this.sent.push(JSON.parse(data)); }
  close() { this.closed = true; this.readyState = 3; }
  open() { this.readyState = 1; this.onopen?.(undefined as never); }
  receive(value: unknown) { this.onmessage?.({ data: JSON.stringify(value) } as never); }
  drop() { this.readyState = 3; this.onclose?.(undefined as never); }
}

afterEach(() => vi.useRealTimers());

async function greeted(socket = new FakeSocket(), onClose?: () => void) {
  const opening = openCloudRelay(socket, { onClose });
  socket.open();
  socket.receive({ hello: { version: "0.40.0", protocol: 1, machine: "cm-host" } });
  return { relay: await opening, socket };
}

describe("a cloud machine's stream", () => {
  it("says hello with the protocol and an empty token, then calls by id and reads each answer", async () => {
    const { relay, socket } = await greeted();
    expect(socket.sent[0]).toEqual({ hello: { token: "", protocol: 1 } });

    const sending = relaySend(relay, "t_1", "Ship it", true);
    const approving = relayApprove(relay, "t_1", { requestId: "r_1", decision: "allow", message: null, answers: null });
    const stopping = relayStop(relay, "t_1");
    expect(socket.sent.slice(1)).toEqual([
      { id: 1, call: "wb_send", args: { threadId: "t_1", text: "Ship it", images: [], files: [], queued: true } },
      { id: 2, call: "wb_approve", args: { threadId: "t_1", requestId: "r_1", decision: "allow", message: null, answers: null } },
      { id: 3, call: "wb_interrupt", args: { threadId: "t_1" } },
    ]);
    // Answers come in the order they finish, and a pushed event between them changes nothing.
    socket.receive({ event: "wb:event", payload: { seq: 9 } });
    socket.receive({ id: 2, ok: null });
    socket.receive({ id: 3, error: "Nothing to stop." });
    socket.receive({ id: 1, ok: { seq: 10 } });
    await expect(approving).resolves.toBeNull();
    await expect(stopping).rejects.toThrow("Nothing to stop.");
    await expect(sending).resolves.toEqual({ seq: 10 });
  });

  it("renames a session with the title alone, as the desktop does", async () => {
    const { relay, socket } = await greeted();
    const renaming = relayRename(relay, "t_1", "Fix the login page");
    expect(socket.sent[1]).toEqual({ id: 1, call: "wb_thread_update", args: { threadId: "t_1", title: "Fix the login page" } });
    socket.receive({ id: 1, ok: { id: "t_1" } });
    await expect(renaming).resolves.toEqual({ id: "t_1" });
  });

  it("reserves a sleep on a host that takes it, says what holds a busy one, and asks an older host nothing", async () => {
    const socket = new FakeSocket();
    const opening = openCloudRelay(socket);
    socket.open();
    socket.receive({ hello: { protocol: 1, features: ["reserve"] } });
    const relay = await opening;
    const granted = relayReserveSleep(relay);
    expect(socket.sent[1]).toEqual({ id: 1, call: "host_reserve", args: { for: "sleep" } });
    socket.receive({ id: 1, ok: { reservedMs: 120000 } });
    await expect(granted).resolves.toEqual({ kind: "reserved" });

    const refused = relayReserveSleep(relay);
    socket.receive({ id: 2, error: "busy: This machine is still in use: an agent waits for your answer." });
    await expect(refused).resolves.toEqual({ kind: "held", why: "This machine is still in use: an agent waits for your answer." });

    const failed = relayReserveSleep(relay);
    socket.receive({ id: 3, error: "The host's sessions are unreadable." });
    await expect(failed).rejects.toThrow("unreadable");

    const { relay: older, socket: olderSocket } = await greeted();
    await expect(relayReserveSleep(older)).resolves.toEqual({ kind: "unchecked" });
    expect(olderSocket.sent).toHaveLength(1);
  });

  it("passes the host's refusal of the hello on, and closes", async () => {
    const socket = new FakeSocket();
    const opening = openCloudRelay(socket);
    socket.open();
    socket.receive({ error: "This Nexus host speaks protocol 2, not 1: update it." });
    await expect(opening).rejects.toMatchObject({ kind: "host", message: "This Nexus host speaks protocol 2, not 1: update it." });
    expect(socket.closed).toBe(true);
  });

  it("reads incremental thread events, reads task output and stops one task", async () => {
    const { relay, socket } = await greeted();
    const task = { threadId: "t_1", taskId: "b1" };
    const events = relayThreadEvents(relay, { threadId: "t_1", afterSeq: 4 });
    const output = relayTaskOutput(relay, task);
    const stop = relayTaskStop(relay, task);
    expect(socket.sent.slice(1)).toEqual([
      { id: 1, call: "wb_thread_events", args: { threadId: "t_1", afterSeq: 4 } },
      { id: 2, call: "wb_task_output", args: task },
      { id: 3, call: "wb_task_stop", args: task },
    ]);
    const log = [{ threadId: "t_1", seq: 5, at: 1200, event: { kind: "backgroundTasks", tasks: [] } }];
    socket.receive({ id: 1, ok: log });
    socket.receive({ id: 2, ok: { output: "ready\n", totalBytes: 8700, truncated: true } });
    socket.receive({ id: 3, ok: null });
    await expect(events).resolves.toEqual(log);
    await expect(output).resolves.toEqual({ output: "ready\n", totalBytes: 8700, truncated: true });
    await expect(stop).resolves.toBeNull();
  });

  it("rejects missing output fields and passes on a task stop refusal", async () => {
    const { relay, socket } = await greeted();
    const task = { threadId: "t_1", taskId: "b1" };
    const output = relayTaskOutput(relay, task);
    const stop = relayTaskStop(relay, task);
    socket.receive({ id: 1, ok: { output: "ready" } });
    socket.receive({ id: 2, error: "That task is not running." });
    await expect(output).rejects.toThrow("The host sent invalid task output.");
    await expect(stop).rejects.toThrow("That task is not running.");
  });

  it("lists, opens, reads and closes side chats using the host's protocol", async () => {
    const { relay, socket } = await greeted();
    const side = { id: "t_side", title: "Side chat", sideChat: true, sourceThreadId: "t_main", status: "idle", createdAt: 100 };
    const event = { threadId: side.id, seq: 5, at: 110, event: { kind: "text", text: "**Read-only answer**" } };
    const listing = relaySideChats(relay);
    const opening = relayStartSideChat(relay, "t_main");
    const reading = relayThreadEvents(relay, { threadId: side.id, afterSeq: 4 });
    const closing = relayCloseSideChat(relay, side.id);
    expect(socket.sent.slice(1)).toEqual([
      { id: 1, call: "wb_threads", args: {} },
      { id: 2, call: "wb_side_chat", args: { threadId: "t_main" } },
      { id: 3, call: "wb_thread_events", args: { threadId: "t_side", afterSeq: 4 } },
      { id: 4, call: "wb_side_chat_close", args: { threadId: "t_side" } },
    ]);
    socket.receive({ id: 1, ok: [{ id: "t_main" }, side] });
    socket.receive({ id: 2, ok: side });
    socket.receive({ id: 3, ok: [event] });
    socket.receive({ id: 4, ok: false });
    await expect(listing).resolves.toEqual([side]);
    await expect(opening).resolves.toEqual(side);
    await expect(reading).resolves.toEqual([event]);
    await expect(closing).resolves.toBe(false);
  });

  it("rejects transcript rows that belong to another thread", async () => {
    const { relay, socket } = await greeted();
    const reading = relayThreadEvents(relay, { threadId: "t_side", afterSeq: 0 });
    socket.receive({ id: 1, ok: [{ threadId: "t_main", seq: 1, at: 1, event: { kind: "user", text: "Main session" } }] });
    await expect(reading).rejects.toThrow("The host sent invalid thread events.");
  });

  it("refuses when the stream closes before the hello: an asleep machine's host is not there", async () => {
    const socket = new FakeSocket();
    const opening = openCloudRelay(socket);
    socket.drop();
    await expect(opening).rejects.toBeInstanceOf(RelayError);
  });

  it("ends the calls in flight when the stream drops, and says so once", async () => {
    const onClose = vi.fn();
    const { relay, socket } = await greeted(new FakeSocket(), onClose);
    const sending = relaySend(relay, "t_1", "hi");
    socket.drop();
    await expect(sending).rejects.toMatchObject({ kind: "closed" });
    expect(relay.open()).toBe(false);
    await expect(relayStop(relay, "t_1")).rejects.toMatchObject({ kind: "closed" });
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("gives up on a call the host never answers, and ends the stream so the next call opens a new one", async () => {
    vi.useFakeTimers();
    const socket = new FakeSocket();
    const onClose = vi.fn();
    const opening = openCloudRelay(socket, { callMs: 1000, onClose });
    socket.open();
    socket.receive({ hello: {} });
    const relay = await opening;
    const stopping = relayStop(relay, "t_1");
    vi.advanceTimersByTime(500);
    const sending = relaySend(relay, "t_1", "hi");
    vi.advanceTimersByTime(500);
    await expect(stopping).rejects.toMatchObject({ kind: "timeout" });
    // A half-open stream gets no close from the network: the timeout ends it here, and the other call with it.
    await expect(sending).rejects.toMatchObject({ kind: "closed" });
    expect(relay.open()).toBe(false);
    expect(socket.closed).toBe(true);
    expect(onClose).toHaveBeenCalledTimes(1);
    // A late close from the socket is not heard twice.
    socket.drop();
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});

describe("sending files on a cloud machine's stream", () => {
  it.each(["bytes", "base64"])("uploads %s in order, within a relay frame, then sends the upload references", async (encoding) => {
    const { relay, socket } = await greeted();
    const mib = 1024 * 1024;
    const raw = Buffer.alloc(4 * mib + 7, 251);
    raw[4 * mib - 1] = 42;
    const bytes = encoding === "bytes" ? raw : raw.toString("base64");
    const sending = relaySendFiles(relay, "t_1", "Use the file", [{ name: "report.pdf", mimeType: "application/pdf", bytes }], true);
    const first = socket.sent[1] as { args: { uploadId: string; data: string } };
    const firstBytes = Buffer.from(first.args.data, "base64");
    expect(firstBytes.length).toBeLessThanOrEqual(4 * mib);
    expect(Buffer.byteLength(JSON.stringify(first))).toBeLessThan(16 * mib);
    expect(first).toMatchObject({ id: 1, call: "wb_attachment_chunk", args: { uploadId: expect.any(String), threadId: "t_1", size: raw.length, offset: 0 } });
    expect(socket.sent).toHaveLength(2);
    socket.receive({ id: 1, ok: { received: firstBytes.length, done: false } });
    await Promise.resolve();
    const last = socket.sent[2] as { args: { data: string } };
    expect(last).toMatchObject({ id: 2, call: "wb_attachment_chunk", args: { uploadId: first.args.uploadId, threadId: "t_1", size: raw.length, offset: firstBytes.length } });
    expect(Buffer.concat([firstBytes, Buffer.from(last.args.data, "base64")]).equals(raw)).toBe(true);
    expect(socket.sent).toHaveLength(3);
    socket.receive({ id: 2, ok: { received: raw.length, done: true } });
    await Promise.resolve();
    expect(socket.sent[3]).toEqual({ id: 3, call: "wb_send_files", args: {
      threadId: "t_1", text: "Use the file", images: [], files: [{ name: "report.pdf", upload: first.args.uploadId }], queued: true,
    } });
    socket.receive({ id: 3, ok: null });
    await expect(sending).resolves.toBeUndefined();
  });

  it.each(["upload", "send"])("cancels each started file when the host refuses the %s", async (failure) => {
    const { relay, socket } = await greeted();
    const files = ["first.txt", "second.txt", "third.txt"].slice(0, failure === "upload" ? 3 : 2)
      .map((name) => ({ name, mimeType: "text/plain", bytes: new Uint8Array([1]) }));
    const refused = expect(relaySendFiles(relay, "t_1", "Read these", files)).rejects.toThrow("The host refused the file.");
    const first = socket.sent[1] as { args: { uploadId: string } };
    socket.receive({ id: 1, ok: { received: 1, done: true } });
    await Promise.resolve();
    const second = socket.sent[2] as { args: { uploadId: string } };
    expect(second.args.uploadId).not.toBe(first.args.uploadId);
    let failed = 2;
    if (failure === "send") {
      socket.receive({ id: 2, ok: { received: 1, done: true } });
      await Promise.resolve();
      expect(socket.sent[3]).toMatchObject({ id: 3, call: "wb_send_files" });
      failed = 3;
    }
    socket.receive({ id: failed, error: "The host refused the file." });
    await Promise.resolve();
    expect(socket.sent.slice(failed + 1)).toEqual([
      { id: failed + 1, call: "wb_attachment_cancel", args: { threadId: "t_1", uploadId: first.args.uploadId } },
      { id: failed + 2, call: "wb_attachment_cancel", args: { threadId: "t_1", uploadId: second.args.uploadId } },
    ]);
    socket.receive({ id: failed + 1, error: "Could not cancel." });
    socket.receive({ id: failed + 2, ok: null });
    await refused;
  });

  it("reports the host's per-file and batch limits", () => {
    const max = 100 * 1024 * 1024;
    const full = { name: "report.pdf", bytes: max };
    expect(cloudFileProblem([full, full])).toBeUndefined();
    expect(cloudFileProblem([{ ...full, bytes: max + 1 }])).toContain("100 MB");
    expect(cloudFileProblem([full, full, { name: "note.txt", bytes: 1 }])).toContain("200 MB");
    expect(cloudFileProblem(Array.from({ length: 11 }, () => ({ name: "note.txt", bytes: 1 })))).toContain("10 files");
  });

  it("reports a dropped connection after the send as unconfirmed", async () => {
    const { relay, socket } = await greeted();
    const files = [{ name: "empty.txt", mimeType: "text/plain", bytes: new Uint8Array() }];
    const unconfirmed = expect(relaySendFiles(relay, "t_1", "", files)).rejects.toMatchObject({
      kind: "unconfirmed", message: "The files may have been sent. Check the transcript before retrying.",
    });
    expect(socket.sent[1]).toMatchObject({ call: "wb_attachment_chunk", args: { size: 0, offset: 0, data: "" } });
    socket.receive({ id: 1, ok: { received: 0, done: true } });
    await Promise.resolve();
    expect(socket.sent[2]).toMatchObject({ call: "wb_send_files" });
    socket.drop();
    await unconfirmed;
  });
});

describe("changes on a cloud machine", () => {
  const threadId = "t_1";
  const git = {
    branch: "feature", repos: null, base: { name: "origin/main" },
    upstream: { ahead: 1, behind: 2 },
    uncommitted: { files: 1 },
  } satisfies Awaited<ReturnType<typeof relayGitState>>;

  it.each([
    {
      call: "wb_git_state", run: (relay: CloudRelay) => relayGitState(relay, { threadId }),
      args: { threadId }, ok: git,
    },
    {
      call: "wb_changed_turns", run: (relay: CloudRelay) => relayChangedTurns(relay, { threadId }),
      args: { threadId }, ok: [6, 15] satisfies Awaited<ReturnType<typeof relayChangedTurns>>,
    },
    {
      call: "wb_changes", run: (relay: CloudRelay) => relayChanges(relay, { threadId, turn: null }),
      args: { threadId, turn: null },
      ok: { diff: "diff --git a/file b/file", truncated: true } satisfies Awaited<ReturnType<typeof relayChanges>>,
    },
    {
      call: "wb_changes", run: (relay: CloudRelay) => relayChanges(relay, { threadId, turn: 15 }),
      args: { threadId, turn: 15 }, ok: { diff: "", truncated: false } satisfies Awaited<ReturnType<typeof relayChanges>>,
    },
    {
      call: "wb_diff", run: (relay: CloudRelay) => relayDiff(relay, { threadId, source: { kind: "commit", id: "facecafe" } }),
      args: { threadId, source: { kind: "commit", id: "facecafe" } },
      ok: { diff: "diff --git a/file b/file", truncated: false } satisfies Awaited<ReturnType<typeof relayDiff>>,
    },
    {
      call: "wb_diff_targets", run: (relay: CloudRelay) => relayDiffTargets(relay, { threadId }),
      args: { threadId },
      ok: { base: "origin/main", commits: [{ short: "facecaf" }] } satisfies Awaited<ReturnType<typeof relayDiffTargets>>,
    },
    {
      call: "wb_commit", run: (relay: CloudRelay) => relayCommit(relay, { threadId, repo: "child", message: "Add file", push: false }),
      args: { threadId, repo: "child", message: "Add file", push: false },
      ok: { ...git, uncommitted: { files: 0 } } satisfies Awaited<ReturnType<typeof relayCommit>>,
    },
    {
      call: "wb_pull_request", run: (relay: CloudRelay) => relayPullRequest(relay, { threadId, title: "Add file", body: "Describe the change." }),
      args: { threadId, title: "Add file", body: "Describe the change." },
      ok: { worktree: { pullRequest: "https://github.com/acme/repo/pull/12" } } satisfies Awaited<ReturnType<typeof relayPullRequest>>,
    },
  ])("sends $call with $args and returns the host answer", async ({ call, run, args, ok }) => {
    const { relay, socket } = await greeted();
    const result = run(relay);
    expect(socket.sent[1]).toEqual({ id: 1, call, args });
    socket.receive({ id: 1, ok });
    await expect(result).resolves.toEqual(ok);
  });

  it("lets a commit with a push finish past the read deadline", async () => {
    vi.useFakeTimers();
    const { relay, socket } = await greeted();
    const result = relayCommit(relay, { threadId, message: "Add file", push: true });
    await vi.advanceTimersByTimeAsync(31_000);
    socket.receive({ id: 1, ok: git });
    await expect(result).resolves.toEqual(git);
  });
});

describe("the core client's cloud machine calls", () => {
  it("addresses the machine's stream with this client's sign-in, as a WebSocket", () => {
    const core = createCoreClient({ baseUrl: "https://gw.test/", apiKey: "nx_token", client: "mobile/1" });
    const opened = core.cloudMachineConnect("cm 1", (url, headers) => ({ url, headers }));
    expect(opened).toEqual({ url: "wss://gw.test/v1/cloud/machines/cm%201/connect", headers: { authorization: "Bearer nx_token", "x-nexus-client": "mobile/1" } });
    expect(createCoreClient({ baseUrl: "http://localhost:4640" }).cloudMachineConnect("cm_1", (url) => url)).toBe("ws://localhost:4640/v1/cloud/machines/cm_1/connect");
    expect(() => createCoreClient({ baseUrl: "" }).cloudMachineConnect("cm_1", (url) => url)).toThrow();
  });

  it("lists machines, reads one, reads its history's threads and wakes it", async () => {
    const calls: { url: string; method: string; key: string | null }[] = [];
    const core = createCoreClient({
      baseUrl: "https://gw.test",
      fetch: async (input, init) => {
        const headers = new Headers(init?.headers);
        calls.push({ url: String(input), method: init?.method ?? "GET", key: headers.get("idempotency-key") });
        return new Response(JSON.stringify({ machines: [], threads: [], enabled: true, machineId: "cm_1", id: "cm_1" }), { headers: { "content-type": "application/json" } });
      },
    });
    await core.cloudMachines();
    await core.cloudMachine("cm_1");
    await core.cloudHistoryThreads("cm_1");
    await core.wakeCloudMachine("cm_1", "wake-1");
    expect(calls).toEqual([
      { url: "https://gw.test/v1/cloud/machines", method: "GET", key: null },
      { url: "https://gw.test/v1/cloud/machines/cm_1", method: "GET", key: null },
      { url: "https://gw.test/v1/cloud/machines/cm_1/history", method: "GET", key: null },
      { url: "https://gw.test/v1/cloud/machines/cm_1/wake", method: "POST", key: "wake-1" },
    ]);
  });
});
