import type { CloudMachine } from "@nexus/kit";
import { RELAY_CALL_MS, relayGitState, type RelaySocket } from "@nexus/kit/cloud-relay";
import { afterEach, describe, expect, it, vi } from "vitest";
import { readCloudChanges } from "./cloud-changes";
import { cloudStatusWord, steerRoute, stillWaking, turnOpen, WAKING } from "./cloud-sessions";
import { cloudSideChats } from "./cloud-side-chats";
import { CloudSteer } from "./cloud-steer";
import { CloudTasks } from "./cloud-tasks";

/** A host that greets each stream and answers each call as `answer` says. */
class Host {
  calls: { call: string; args: Record<string, unknown> }[] = [];
  opened = 0;
  refuse = false;
  /** The host's answer to a call; none, and it never answers. */
  answer: (call: string) => { ok?: unknown; error?: string } | undefined = () => ({ ok: null });
  socket = (): RelaySocket => {
    this.opened++;
    const host = this;
    const socket: RelaySocket & { readyState: number } = {
      readyState: 0, onopen: null, onerror: null, onclose: null, onmessage: null,
      send(data: string) {
        const message = JSON.parse(data) as { id?: number; call?: string; args?: Record<string, unknown>; hello?: unknown };
        const reply = (value: unknown) => queueMicrotask(() => socket.onmessage?.({ data: JSON.stringify(value) } as never));
        if (message.hello) return reply({ hello: { protocol: 1 } });
        host.calls.push({ call: message.call!, args: message.args! });
        const answer = host.answer(message.call!);
        if (answer) reply({ id: message.id, ...answer });
      },
      close() { socket.readyState = 3; },
    };
    queueMicrotask(() => {
      if (host.refuse) { socket.readyState = 3; socket.onclose?.(undefined as never); return; }
      socket.readyState = 1;
      socket.onopen?.(undefined as never);
    });
    return socket;
  };
}

const machine = (fields: Partial<CloudMachine> = {}) => ({ id: "cm_1", hostOnline: true, state: "ready", ...fields }) as CloudMachine;

function core(host: Host, machines: CloudMachine[] = [machine()]) {
  let look = 0;
  return {
    sendCloudSessionMessage: vi.fn(async () => ({}) as never),
    answerCloudSession: vi.fn(async () => ({}) as never),
    stopCloudSession: vi.fn(async () => ({}) as never),
    cloudMachine: vi.fn(async () => machines[Math.min(look++, machines.length - 1)]!),
    wakeCloudMachine: vi.fn(async () => machine({ state: "starting", hostOnline: false })),
    cloudMachineConnect: <T,>(id: string, open: (url: string, headers: Record<string, string>) => T) => open(`wss://gw.test/v1/cloud/machines/${id}/connect`, {}),
    host,
  };
}

afterEach(() => vi.useRealTimers());

const desk = { sessionId: null, machineId: "cm_1", threadId: "t_1" };
const gateway = { sessionId: "cs_1", machineId: "cm_1", threadId: "t_1" };

describe("steering a cloud session from the phone", () => {
  it("sends a desktop session's message, an answer and Stop to its host on one stream", async () => {
    const host = new Host();
    const steer = new CloudSteer(core(host), host.socket, async () => undefined);
    await steer.send(desk, "Use the blue button", true);
    await steer.approve(desk, { requestId: "r_1", decision: "deny", message: "Run the tests first", answers: null });
    expect(await steer.stop(desk)).toBe("interrupted");
    expect(host.opened).toBe(1);
    expect(host.calls).toEqual([
      { call: "wb_send", args: { threadId: "t_1", text: "Use the blue button", images: [], files: [], queued: true } },
      { call: "wb_approve", args: { threadId: "t_1", requestId: "r_1", decision: "deny", message: "Run the tests first", answers: null } },
      { call: "wb_interrupt", args: { threadId: "t_1" } },
    ]);
  });

  it("sends a Gateway session's message through Gateway, with one key for a retry of the same text", async () => {
    const host = new Host();
    const client = core(host);
    client.sendCloudSessionMessage.mockRejectedValueOnce(new Error("offline"));
    const steer = new CloudSteer(client, host.socket, async () => undefined);
    await expect(steer.send(gateway, "Go on", false)).rejects.toThrow("offline");
    await steer.send(gateway, "Go on", false);
    const keys = client.sendCloudSessionMessage.mock.calls.map((call) => (call as unknown[])[2]);
    expect(keys[0]).toBe(keys[1]);
    expect(host.opened).toBe(0);
  });

  it("sends a Gateway session's Allow or Deny to Gateway's queue, with the body Gateway reads, and opens no stream", async () => {
    const host = new Host();
    const client = core(host, [machine({ state: "sleeping", hostOnline: false })]);
    const steer = new CloudSteer(client, host.socket, async () => undefined);
    await steer.approve(gateway, { requestId: "r_1", decision: "allow", message: null, answers: null });
    await steer.approve(gateway, { requestId: "r_2", decision: "deny", message: "Run the tests first", answers: null });
    expect(client.answerCloudSession.mock.calls).toEqual([
      ["cs_1", { requestId: "r_1", decision: "allow", message: null }],
      ["cs_1", { requestId: "r_2", decision: "deny", message: "Run the tests first" }],
    ]);
    expect(host.opened).toBe(0);
    expect(client.wakeCloudMachine).not.toHaveBeenCalled();
  });

  it("sends a Gateway session's Allow for the session to its host, as Gateway's route does not take it", async () => {
    const host = new Host();
    const client = core(host);
    await new CloudSteer(client, host.socket, async () => undefined).approve(gateway, { requestId: "r_1", decision: "allowSession", message: null, answers: null });
    expect(client.answerCloudSession).not.toHaveBeenCalled();
    expect(host.calls.map(({ call }) => call)).toEqual(["wb_approve"]);
  });

  it("wakes a sleeping machine, waits for its host, then answers the request", async () => {
    const host = new Host();
    host.refuse = true;
    const client = core(host, [machine({ state: "sleeping", hostOnline: false }), machine({ state: "starting", hostOnline: false }), machine()]);
    const waits: number[] = [];
    const steer = new CloudSteer(client, host.socket, async (ms) => { waits.push(ms); host.refuse = false; });
    await steer.approve(desk, { requestId: "r_1", decision: "allow", message: null, answers: null });
    expect(client.wakeCloudMachine).toHaveBeenCalledTimes(1);
    expect(host.calls.map(({ call }) => call)).toEqual(["wb_approve"]);
    expect(waits.length).toBeGreaterThan(0);
  });

  it("wakes once to read background tasks, reads their output and refreshes after a stop", async () => {
    const host = new Host();
    host.refuse = true;
    let stopped = false;
    host.answer = (call) => {
      switch (call) {
        case "wb_thread_events": return { ok: [{
          threadId: "t_1", seq: stopped ? 2 : 1, at: stopped ? 2200 : 1000,
          event: { kind: "task", taskId: "b1", taskType: "local_bash", description: "npm test",
            status: stopped ? "stopped" : "running", detail: { backgrounded: true } },
        }] };
        case "wb_task_output": return { ok: { output: "\x1b[31mOne failure\x1b[0m\n", totalBytes: 21, truncated: false } };
        case "wb_task_stop": stopped = true; return { ok: null };
        default: return { error: "Unexpected call." };
      }
    };
    const client = core(host, [machine({ state: "sleeping", hostOnline: false }), machine()]);
    const steer = new CloudSteer(client, host.socket, async () => { host.refuse = false; });
    const tasks = new CloudTasks(steer, desk);

    const log = await tasks.read();
    expect(log.tasks()).toMatchObject([{ id: "b1", command: "npm test", status: "running" }]);
    await expect(tasks.output("b1")).resolves.toEqual({ output: "One failure\n", truncated: false });
    expect((await tasks.stop("b1")).tasks()).toMatchObject([{ id: "b1", status: "stopped", endedAt: 2200 }]);
    expect(client.wakeCloudMachine).toHaveBeenCalledTimes(1);
    expect(host.opened).toBe(2);
    expect(host.calls.at(-1)).toEqual({ call: "wb_thread_events", args: { threadId: "t_1", afterSeq: 1 } });
    steer.dispose();
  });

  it("wakes a Gateway session's sleeping machine before sending a message with files to the host", async () => {
    const host = new Host();
    host.refuse = true;
    host.answer = (call) => call === "wb_attachment_chunk" ? { ok: { received: 2, done: true } } : { ok: null };
    const client = core(host, [machine({ state: "sleeping", hostOnline: false }), machine()]);
    const steer = new CloudSteer(client, host.socket, async () => { host.refuse = false; });
    await steer.send(gateway, "", true, [{ name: "photo.jpg", mimeType: "image/jpeg", bytes: new Uint8Array([255, 216]) }]);
    expect(client.wakeCloudMachine).toHaveBeenCalledOnce();
    expect(client.sendCloudSessionMessage).not.toHaveBeenCalled();
    expect(host.calls).toEqual([
      { call: "wb_attachment_chunk", args: { threadId: "t_1", uploadId: expect.any(String), size: 2, offset: 0, data: "/9g=" } },
      { call: "wb_send_files", args: { threadId: "t_1", text: "", images: [], files: [{ name: "photo.jpg", upload: host.calls[0]?.args.uploadId }], queued: true } },
    ]);
  });

  it.each([gateway, desk])("wakes and lists side chats through the host for session $sessionId", async (target) => {
    const host = new Host();
    host.refuse = true;
    host.answer = (call) => call === "wb_threads" ? { ok: [] } : { error: "Unexpected call." };
    const client = core(host, [machine({ state: "sleeping", hostOnline: false }), machine()]);
    const steer = new CloudSteer(client, host.socket, async () => { host.refuse = false; });
    await expect(cloudSideChats(steer, target).list()).resolves.toEqual([]);
    expect(client.wakeCloudMachine).toHaveBeenCalledWith(target.machineId, expect.any(String));
    expect(host.calls).toEqual([{ call: "wb_threads", args: {} }]);
    steer.dispose();
  });

  it("passes on a refusal from an awake host, and says when the machine is gone", async () => {
    const host = new Host();
    host.refuse = true;
    const client = core(host);
    await expect(new CloudSteer(client, host.socket, async () => undefined).stop(desk)).rejects.toThrow();
    expect(client.stopCloudSession).not.toHaveBeenCalled();
    const gone = core(host, [machine({ state: "gone", hostOnline: false })]);
    await expect(new CloudSteer(gone, host.socket, async () => undefined).send(desk, "hi", false)).rejects.toThrow("gone");
  });

  it("reports an unreachable host without ending the Gateway session", async () => {
    const host = new Host();
    host.refuse = true;
    const client = core(host);
    const steer = new CloudSteer(client, host.socket, async () => undefined);
    await expect(steer.stop(gateway)).resolves.toBe("unreachable");
    expect(client.stopCloudSession).not.toHaveBeenCalled();

    host.refuse = false;
    await expect(steer.stop(gateway)).resolves.toBe("interrupted");
    expect(host.calls).toEqual([{ call: "wb_interrupt", args: { threadId: "t_1" } }]);
    expect(client.stopCloudSession).not.toHaveBeenCalled();
  });

  it("ends a Gateway session on an explicit call with an idempotency key", async () => {
    const host = new Host();
    const client = core(host);
    const steer = new CloudSteer(client, host.socket, async () => undefined);
    await expect(steer.end(gateway.sessionId)).resolves.toBe("ended");
    expect(client.stopCloudSession).toHaveBeenCalledExactlyOnceWith(gateway.sessionId, expect.stringMatching(/\S/));
    expect(host.opened).toBe(0);
  });

  it("ends nothing when the host answers Stop with an error: the error is passed on", async () => {
    const host = new Host();
    host.answer = () => ({ error: "Nothing to stop." });
    const client = core(host);
    await expect(new CloudSteer(client, host.socket, async () => undefined).stop(gateway)).rejects.toThrow("Nothing to stop.");
    expect(client.stopCloudSession).not.toHaveBeenCalled();
  });

  it("ends nothing when the host does not answer Stop in time", async () => {
    vi.useFakeTimers();
    const host = new Host();
    host.answer = () => undefined;
    const client = core(host);
    const stopping = expect(new CloudSteer(client, host.socket, async () => undefined).stop(gateway)).rejects.toMatchObject({ kind: "timeout" });
    await vi.advanceTimersByTimeAsync(RELAY_CALL_MS);
    await stopping;
    expect(client.stopCloudSession).not.toHaveBeenCalled();
  });

  it("drops a stream whose host stopped answering, so the next tap opens a new one, and retries nothing itself", async () => {
    vi.useFakeTimers();
    const host = new Host();
    const steer = new CloudSteer(core(host), host.socket, async () => undefined);
    await steer.send(desk, "Go on", false);
    host.answer = () => undefined;
    const approval = { requestId: "r_1", decision: "allow" as const, message: null, answers: null };
    const approving = expect(steer.approve(desk, approval)).rejects.toMatchObject({ kind: "timeout" });
    await vi.advanceTimersByTimeAsync(RELAY_CALL_MS);
    await approving;
    expect(host.calls.map(({ call }) => call)).toEqual(["wb_send", "wb_approve"]);
    host.answer = () => ({ ok: null });
    await steer.approve(desk, approval);
    expect(host.opened).toBe(2);
    expect(host.calls.map(({ call }) => call)).toEqual(["wb_send", "wb_approve", "wb_approve"]);
  });

  it("renames through the host, waking a sleeping machine first, for a Gateway session too", async () => {
    const host = new Host();
    host.refuse = true;
    const client = core(host, [machine({ state: "sleeping", hostOnline: false }), machine()]);
    const steer = new CloudSteer(client, host.socket, async () => { host.refuse = false; });
    await steer.rename(gateway, "Fix the login page");
    expect(client.wakeCloudMachine).toHaveBeenCalledTimes(1);
    expect(host.calls).toEqual([{ call: "wb_thread_update", args: { threadId: "t_1", title: "Fix the login page" } }]);
    await expect(steer.rename({ ...desk, threadId: null }, "x")).rejects.toThrow("isn't ready");
  });

  it("opens the stream again after it closed", async () => {
    const host = new Host();
    const steer = new CloudSteer(core(host), host.socket, async () => undefined);
    await steer.stop(desk);
    steer.close();
    await steer.stop(desk);
    expect(host.opened).toBe(2);
  });
});

describe("running Changes calls on a session's machine", () => {
  const git = {
    path: "/work", branch: "feature", branches: [], repos: null, upstream: null, base: null,
    uncommitted: { files: 1, insertions: 1, deletions: 0 },
  };
  const diff = { diff: "diff --git a/readme b/readme\n@@ -0,0 +1 @@\n+Hello\n", truncated: false };

  it.each([
    { turns: [7], call: "wb_changes", args: { turn: null } },
    { turns: [], call: "wb_diff", args: { source: { kind: "uncommitted" } } },
  ])("wakes first, then reads $call on the same host connection", async ({ turns, call, args }) => {
    const host = new Host();
    host.refuse = true;
    host.answer = (name) => {
      switch (name) {
        case "wb_git_state": return { ok: git };
        case "wb_changed_turns": return { ok: turns };
        case "wb_diff_targets": return { ok: { base: "origin/main", commits: [] } };
        case call: return { ok: diff };
        default: return { error: "Unexpected call." };
      }
    };
    const client = core(host, [machine({ state: "sleeping", hostOnline: false }), machine()]);
    const steer = new CloudSteer(client, host.socket, async () => { host.refuse = false; });
    const onWake = vi.fn(() => expect(host.calls).toEqual([]));
    const result = await steer.runOnMachine(gateway, readCloudChanges, onWake);
    expect(onWake).toHaveBeenCalledTimes(1);
    expect(client.wakeCloudMachine).toHaveBeenCalledExactlyOnceWith("cm_1", expect.any(String));
    expect(host.calls.at(-1)).toEqual({ call, args: { threadId: "t_1", ...args } });
    expect(result.files).toMatchObject([{ path: "readme", added: 1, removed: 0 }]);
    await expect(steer.runOnMachine(gateway, (relay, threadId) => relayGitState(relay, { threadId }))).resolves.toEqual(git);
    expect(host.opened).toBe(2);
  });

  it("reports the host's error without waking or retrying", async () => {
    const host = new Host();
    host.answer = () => ({ error: "This session's folder is gone." });
    const client = core(host);
    const steer = new CloudSteer(client, host.socket);
    const onWake = vi.fn();
    const read = steer.runOnMachine(desk, (relay, threadId) => relayGitState(relay, { threadId }), onWake);
    await expect(read).rejects.toThrow("This session's folder is gone.");
    expect(onWake).not.toHaveBeenCalled();
    expect(client.wakeCloudMachine).not.toHaveBeenCalled();
    expect(host.calls).toHaveLength(1);
  });

  it("does not run a call if its screen closes during wake", async () => {
    const host = new Host();
    host.refuse = true;
    const client = core(host, [machine({ state: "sleeping", hostOnline: false }), machine()]);
    const steer = new CloudSteer(client, host.socket, async () => {
      host.refuse = false;
      steer.dispose();
    });
    const result = steer.runOnMachine(gateway, readCloudChanges);
    await expect(result).rejects.toThrow();
    expect(client.wakeCloudMachine).toHaveBeenCalledTimes(1);
    expect(host.calls).toEqual([]);
    expect(host.opened).toBe(1);
  });
});

describe("the pure parts", () => {
  it("routes a Gateway session's message and plain answer through Gateway, and the rest to the host", () => {
    expect(steerRoute("send", { sessionId: "cs_1" })).toBe("gateway");
    expect(steerRoute("send", { sessionId: null })).toBe("host");
    expect(steerRoute("approve", { sessionId: "cs_1" }, { decision: "allow", answers: null })).toBe("gateway");
    expect(steerRoute("approve", { sessionId: "cs_1" }, { decision: "deny", answers: null })).toBe("gateway");
    // Gateway's route takes allow or deny and a message: Allow for the session and a question's answers go to the host.
    expect(steerRoute("approve", { sessionId: "cs_1" }, { decision: "allowSession", answers: null })).toBe("host");
    expect(steerRoute("approve", { sessionId: "cs_1" }, { decision: "allow", answers: { branch: "main" } })).toBe("host");
    expect(steerRoute("approve", { sessionId: null }, { decision: "allow", answers: null })).toBe("host");
    expect(steerRoute("stop", { sessionId: "cs_1" })).toBe("host");
  });

  it("says a session sent something while asleep is waking, until its host is online", () => {
    expect(stillWaking({ state: "sleeping", hostOnline: false })).toBe(true);
    expect(stillWaking({ state: "starting", hostOnline: false })).toBe(true);
    expect(stillWaking({ state: "ready", hostOnline: true })).toBe(false);
    expect(stillWaking({ state: "gone", hostOnline: false })).toBe(false);
    const asleep = { failed: false, asleep: true, starting: null, queuedUntil: null };
    expect(cloudStatusWord(asleep, { asks: 0, working: false, waking: true, stopped: false })).toBe("Waking");
    expect(cloudStatusWord(asleep, { asks: 0, working: false, waking: false, stopped: false })).toBe("Asleep");
    expect(cloudStatusWord(asleep, { asks: 1, working: false, waking: true, stopped: false })).toBe("Needs you");
    expect(WAKING).toBe("Waking. Your message waits.");
  });

  it("reads a turn as open from its start until its end", () => {
    expect(turnOpen([{ kind: "turnStart" }, { kind: "text" }])).toBe(true);
    expect(turnOpen([{ kind: "turnStart" }, { kind: "turnEnd" }])).toBe(false);
    expect(turnOpen([{ kind: "user" }])).toBe(false);
  });
});
