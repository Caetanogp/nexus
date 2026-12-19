import { SessionServerClient, type ServerSocket } from "@nexus/kit/session-server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ComputerLinks, type ComputerLinksDeps } from "./computer-links";
import { linkStateText } from "./computer-status";
import { serverCarrier } from "./session-server-carrier";

class FakeSocket implements ServerSocket {
  readyState = 0;
  onopen: ((event: never) => void) | null = null;
  onerror: ((event: never) => void) | null = null;
  onclose: ((event: never) => void) | null = null;
  onmessage: ((event: never) => void) | null = null;
  sent: Record<string, unknown>[] = [];
  send(data: string) { this.sent.push(JSON.parse(data) as Record<string, unknown>); }
  close(code = 1000) {
    if (this.readyState === 3) return;
    this.readyState = 3;
    this.onclose?.({ code } as never);
  }
  receive(message: Record<string, unknown>) { this.onmessage?.({ data: JSON.stringify(message) } as never); }
  accept(more: Record<string, unknown>[] = []) {
    this.readyState = 1;
    this.receive({ type: "hello", features: [], computers: [{ computerId: "mac", name: "MacBook", online: true }, { computerId: "mini", name: "Mini", online: false }, ...more] });
  }
}

/** The app's links with Gateway's session server as their carrier. No device link opens: the computer is no destination. */
function setup(allowed = true) {
  const sockets: FakeSocket[] = [];
  const client = new SessionServerClient({ open: () => { const socket = new FakeSocket(); sockets.push(socket); return socket; }, random: () => 0 });
  const peer = vi.fn(async () => undefined);
  const deps: ComputerLinksDeps = {
    carrier: serverCarrier(client, () => allowed),
    peer,
    relay: () => { throw new Error("no relay"); },
    dial: () => { throw new Error("no direct path"); },
    remembered: { get: () => undefined, set: () => undefined },
    gatewayNow: () => 0,
    verify: async () => true,
  };
  return { client, links: new ComputerLinks(deps), peer, last: () => sockets.at(-1)! };
}

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

describe("the session server as the links' carrier", () => {
  it("carries a command to any computer it knows, and settles it from Gateway's states", async () => {
    const { client, links, last } = setup();
    client.start();
    await vi.advanceTimersByTimeAsync(0);
    last().accept();
    expect(links.live("mac")).toBe(true);
    // A computer that is asleep is still carried: Gateway queues its commands until it connects.
    expect(links.live("mini")).toBe(true);
    expect(links.online("mini")).toBe(false);
    const states: string[] = [];
    const sent = links.command("mini", { threadId: "s1", action: { kind: "send", text: "hi" } }, (state) => states.push(state));
    expect(sent.sent).toBe(true);
    expect(last().sent.at(-1)).toEqual({ type: "command", id: sent.id, computerId: "mini", sessionId: "s1", action: { kind: "send", text: "hi" } });
    last().receive({ type: "command.state", id: sent.id, state: "queued" });
    last().receive({ type: "command.state", id: sent.id, state: "expired" });
    await expect(sent.done).resolves.toEqual({ state: "rejected", reason: "expired" });
    expect(states).toEqual([]);
  });

  it("gives the control state in the link's words", async () => {
    const { client, links, last } = setup();
    client.start();
    await vi.advanceTimersByTimeAsync(0);
    last().accept();
    const controls: unknown[] = [];
    links.watch("mac", "s1", Number.MAX_SAFE_INTEGER, { control: (control) => controls.push(control) });
    last().receive({ type: "control", computerId: "mac", sessionId: "s1", enabled: false, reason: "policy" });
    expect(controls).toEqual([{ threadId: "s1", enabled: false, reason: "policy" }]);
    expect(links.control("mac", "s1")).toEqual({ threadId: "s1", enabled: false, reason: "policy" });
  });

  it("says each computer's state, and why Gateway refused this phone", async () => {
    const { client, links, last } = setup();
    client.start();
    await vi.advanceTimersByTimeAsync(0);
    last().accept();
    expect(links.state("mac")).toEqual({ kind: "relay" });
    expect(links.state("mini")).toEqual({ kind: "offline" });
    last().receive({ type: "computer", computerId: "mini", online: true });
    expect(links.state("mini")).toEqual({ kind: "relay" });
    last().receive({ type: "bye", reason: "revoked" });
    last().close(1008);
    expect(links.state("mac")).toEqual({ kind: "error", reason: "access_ended" });
  });

  it("says the phone waits for an approval, not that its access ended", async () => {
    const { client, links, last } = setup();
    client.start();
    await vi.advanceTimersByTimeAsync(0);
    last().accept();
    last().receive({ type: "bye", reason: "device_approval_required" });
    last().close(1008);
    expect(links.state("mac")).toEqual({ kind: "error", reason: "approval_required" });
    expect(linkStateText({ kind: "error", reason: "approval_required" }, "Mac")).toBe("Approve this device from one of your trusted devices.");
  });

  it("carries a cloud machine's session with no device link and no control message, and steers it by cm_ and cs_", async () => {
    const { client, links, peer, last } = setup();
    client.start();
    await vi.advanceTimersByTimeAsync(0);
    last().accept([{ computerId: "cm_01HZX", name: "Build box", online: false, kind: "cloud" }]);
    expect(links.live("cm_01HZX")).toBe(true);
    expect(links.state("cm_01HZX")).toEqual({ kind: "offline" });
    // No device link opens to a cloud machine; a computer's still tries.
    links.acquire("cm_01HZX")();
    await vi.advanceTimersByTimeAsync(0);
    expect(peer).not.toHaveBeenCalled();
    expect(links.status("cm_01HZX")).toBe("idle");
    links.acquire("mac")();
    await vi.advanceTimersByTimeAsync(0);
    expect(peer).toHaveBeenCalledWith("mac");
    // Gateway sends no control state for a cloud session: it takes commands while Gateway serves it.
    expect(links.control("cm_01HZX", "cs_01HZY")).toEqual({ threadId: "cs_01HZY", enabled: true });
    expect(links.control("mac", "s1")).toBeUndefined();
    const sent = links.command("cm_01HZX", { threadId: "cs_01HZY", action: { kind: "stop" } });
    expect(last().sent.at(-1)).toEqual({ type: "command", id: sent.id, computerId: "cm_01HZX", sessionId: "cs_01HZY", action: { kind: "stop" } });
    last().receive({ type: "command.state", id: sent.id, state: "completed" });
    await expect(sent.done).resolves.toEqual({ state: "completed" });
  });

  it("leaves the links as they were for an end-to-end organization", async () => {
    const { client, links, last } = setup();
    client.start();
    await vi.advanceTimersByTimeAsync(0);
    last().onerror?.({ message: "bad response code 409" } as never);
    await vi.advanceTimersByTimeAsync(0);
    expect(client.state).toEqual({ kind: "unavailable", reason: "end_to_end_org" });
    expect(links.live("mac")).toBe(false);
    expect(links.state("mac")).toBeUndefined();
    await expect(links.request("mac", {})).rejects.toMatchObject({ kind: "closed" });
  });

  it("carries nothing while this phone may not use it", async () => {
    const { client, links, last } = setup(false);
    client.start();
    await vi.advanceTimersByTimeAsync(0);
    last().accept();
    expect(links.live("mac")).toBe(false);
    expect(links.state("mac")).toBeUndefined();
  });
});
