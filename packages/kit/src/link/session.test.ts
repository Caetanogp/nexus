import { afterEach, describe, expect, it, vi } from "vitest";
import { ACK_DELAY_MS, ACK_EVERY, endReason, LinkError, type LinkSession as Session, LinkSession, type LinkTransport, MAX_UNACKED_MESSAGES } from "./device-link";
import type { LinkHello } from "./protocol";

/** A transport the test drives: what the phone sent, messages from the computer, and an end. */
function transport(hello: Partial<LinkHello> = {}) {
  const sent: Record<string, unknown>[] = [];
  let handler: ((message: Record<string, unknown>) => void) | undefined;
  let onEnd: ((error: LinkError) => void) | undefined;
  let open = true;
  let closedWith: number | undefined;
  const fake: LinkTransport & { sent: typeof sent; deliver(message: Record<string, unknown>): void; drop(error?: LinkError): void; closedWith?: number } = {
    hello: { type: "hello", name: "Studio", generation: 1, capabilities: [], direct: [], features: ["resume"], session: "s1", ...hello },
    get resumes() { return fake.hello.features.includes("resume"); },
    get open() { return open; },
    send(value) {
      if (!open) throw new LinkError("closed");
      sent.push(value as Record<string, unknown>);
    },
    listen(next) { handler = next; },
    onEnd(next) { onEnd = next; },
    probe: async () => open,
    close(code) {
      if (!open) return;
      open = false;
      closedWith = code;
      fake.closedWith = code;
      onEnd?.(new LinkError("closed", undefined, undefined, { code }));
    },
    sent,
    deliver: (message) => handler?.(message),
    drop(error = new LinkError("dead")) {
      open = false;
      onEnd?.(error);
    },
  };
  void closedWith;
  return fake;
}

afterEach(() => {
  vi.useRealTimers();
});

const numbered = (sent: Record<string, unknown>[]) => sent.filter((message) => typeof message.n === "number");

describe("LinkSession with resume", () => {
  it("numbers what it sends, acks what it processed after 250 ms or 32 messages, and drops what the computer acked", async () => {
    vi.useFakeTimers();
    const session = new LinkSession();
    const link = transport();
    session.attach(link);
    const reply = session.request({ q: 1 });
    session.watch("t1", 4, {});
    expect(link.sent).toEqual([{ type: "request", id: expect.any(String), request: { q: 1 }, n: 1 }, { type: "watch", threadId: "t1", after: 4, n: 2 }]);
    link.deliver({ type: "reply", id: link.sent[0]!.id, reply: "ok", n: 1 });
    await expect(reply).resolves.toBe("ok");
    expect(link.sent.filter((message) => message.type === "ack")).toEqual([]);
    vi.advanceTimersByTime(ACK_DELAY_MS);
    expect(link.sent.at(-1)).toEqual({ type: "ack", n: 1 });
    for (let n = 2; n < 2 + ACK_EVERY; n++) link.deliver({ type: "thread", threadId: "t1", n });
    expect(link.sent.at(-1)).toEqual({ type: "ack", n: 1 + ACK_EVERY });
    // A duplicate from a replay is dropped silently.
    const events = vi.fn();
    session.watch("t2", 0, { events });
    link.deliver({ type: "events", threadId: "t2", events: [{ seq: 1 }], n: 2 });
    expect(events).not.toHaveBeenCalled();
    link.deliver({ type: "ack", n: 2 });
    expect(session.ticket()).toEqual({ session: "s1", n: 1 + ACK_EVERY });
  });

  it("closes 4000 on a gap", () => {
    const session = new LinkSession();
    const link = transport();
    session.attach(link);
    link.deliver({ type: "thread", threadId: "t", n: 2 });
    expect(link.closedWith).toBe(4000);
  });

  it("resumes after a drop with nothing lost both ways, and no one hears of the drop", async () => {
    const onEnd = vi.fn();
    const session = new LinkSession({ onEnd });
    const first = transport();
    session.attach(first);
    const events = vi.fn();
    session.watch("t1", 0, { events });
    const states: string[] = [];
    const command = session.command({ threadId: "t1", action: { kind: "send", text: "hi" } }, (state) => states.push(state));
    expect(command.sent).toBe(true);
    first.deliver({ type: "events", threadId: "t1", events: [{ seq: 1 }], n: 1 });
    // The link drops with the command's frame unacked, and the computer's message 2 not yet received.
    first.drop();
    expect(onEnd).toHaveBeenCalledWith(expect.any(LinkError), true);
    expect(session.open).toBe(false);
    const ticket = session.ticket();
    expect(ticket).toEqual({ session: "s1", n: 1 });
    // A new command while no transport carries the session is refused at once: nothing was numbered or sent.
    const second = session.command({ threadId: "t1", action: { kind: "stop" } });
    expect(second.sent).toBe(false);
    await expect(second.done).rejects.toMatchObject({ kind: "closed" });

    const next = transport({ resumed: true, n: 1, session: "s1" });
    session.attach(next);
    // The computer processed the phone's message 1 (watch); the phone re-sends message 2 (the command).
    expect(numbered(next.sent)).toEqual([{ type: "command", id: command.id, threadId: "t1", action: { kind: "send", text: "hi" }, n: 2 }]);
    // The computer re-sends its message 1 (dropped: processed) and 2, then goes on.
    next.deliver({ type: "events", threadId: "t1", events: [{ seq: 1 }], n: 1 });
    next.deliver({ type: "events", threadId: "t1", events: [{ seq: 2 }], n: 2 });
    next.deliver({ type: "command.state", id: command.id, state: "completed", n: 3 });
    await expect(command.done).resolves.toEqual({ state: "completed" });
    expect(states).toEqual(["completed"]);
    expect(events.mock.calls).toEqual([[[{ seq: 1 }]], [[{ seq: 2 }]]]);
    // Numbering goes on where it was.
    session.request({});
    expect(numbered(next.sent).at(-1)).toMatchObject({ type: "request", n: 3 });
  });

  it("starts afresh when the computer could not resume: watches again from the last event, the command unconfirmed", async () => {
    const session = new LinkSession();
    const first = transport();
    session.attach(first);
    session.watch("t1", 0, {});
    const command = session.command({ threadId: "t1", action: { kind: "send", text: "hi" } });
    first.deliver({ type: "events", threadId: "t1", events: [{ seq: 7 }], n: 1 });
    first.drop();
    const next = transport({ resumed: false, session: "s2" });
    session.attach(next);
    await expect(command.done).rejects.toBeInstanceOf(LinkError);
    expect(next.sent).toEqual([{ type: "watch", threadId: "t1", after: 7, n: 1 }]);
    expect(session.ticket()).toEqual({ session: "s2", n: 0 });
  });

  it("falls back the same way with a computer that does not offer resume, and sends no numbers or acks", async () => {
    vi.useFakeTimers();
    const onEnd = vi.fn();
    const session = new LinkSession({ onEnd });
    const first = transport({ features: [], session: undefined });
    session.attach(first);
    session.watch("t1", 3, {});
    const command = session.command({ threadId: "t1", action: { kind: "stop" } });
    first.deliver({ type: "events", threadId: "t1", events: [{ seq: 5 }] });
    vi.advanceTimersByTime(1000);
    expect(first.sent).toEqual([{ type: "watch", threadId: "t1", after: 3 }, { type: "command", id: command.id, threadId: "t1", action: { kind: "stop" } }]);
    first.drop();
    // Nothing resumes it: the command is given up at once.
    expect(onEnd).toHaveBeenCalledWith(expect.any(LinkError), false);
    await expect(command.done).rejects.toBeInstanceOf(LinkError);
    expect(session.ticket()).toBeUndefined();
    const next = transport({ features: [] });
    session.attach(next);
    expect(next.sent).toEqual([{ type: "watch", threadId: "t1", after: 5 }]);
  });

  it("ends a watch the computer ends, so neither a resume nor a fresh link sends it again", () => {
    const session = new LinkSession();
    const first = transport();
    session.attach(first);
    const error = vi.fn();
    session.watch("t1", 0, { error });
    session.watch("t2", 0, {});
    first.deliver({ type: "error", threadId: "t1", code: "content_stays", message: "Stays on the computer.", n: 1 });
    expect(error).toHaveBeenCalledWith("content_stays", "Stays on the computer.");
    first.drop();
    const next = transport({ resumed: false, session: "s2" });
    session.attach(next);
    expect(next.sent.filter((message) => message.type === "watch")).toEqual([{ type: "watch", threadId: "t2", after: 0, n: 1 }]);
  });

  it("is no longer resumable past 1024 unacked messages, and keeps running", () => {
    const session: Session = new LinkSession();
    const link = transport();
    session.attach(link);
    for (let i = 0; i <= MAX_UNACKED_MESSAGES; i++) session.watch(`t${i}`, 0, {});
    expect(session.open).toBe(true);
    expect(session.ticket()).toBeUndefined();
  });

  it("does not offer a resume past the computer's 120 s", () => {
    let now = 0;
    const session = new LinkSession({ now: () => now });
    const link = transport();
    session.attach(link);
    link.drop();
    expect(session.ticket()).toEqual({ session: "s1", n: 0 });
    now = 120_000;
    expect(session.ticket()).toBeUndefined();
  });

  it("acks before a graceful suspend, and stays resumable", () => {
    const session = new LinkSession();
    const link = transport();
    session.attach(link);
    link.deliver({ type: "thread", threadId: "t", n: 1 });
    session.suspend();
    expect(link.sent.at(-1)).toEqual({ type: "ack", n: 1 });
    expect(link.closedWith).toBe(1000);
    expect(session.ticket()).toEqual({ session: "s1", n: 1 });
  });
});

describe("endReason", () => {
  it("trusts bye over the close code, and reads the computer's codes", () => {
    expect(endReason(new LinkError("closed", undefined, undefined, { bye: "computer_sleeping", code: 4002 }))).toBe("computer_sleeping");
    expect(endReason(new LinkError("closed", undefined, undefined, { code: 4002 }))).toBe("revoked");
    expect(endReason(new LinkError("closed", undefined, undefined, { code: 4005 }))).toBe("computer_sleeping");
    expect(endReason(new LinkError("closed", undefined, undefined, { code: 1000 }))).toBeUndefined();
  });
});
