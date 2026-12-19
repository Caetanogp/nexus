import { ed25519 } from "@noble/curves/ed25519.js";
import { afterEach, describe, expect, it, vi } from "vitest";
import { endReason, openLinkTransport, LinkError, LinkReplyError, type LinkSocket, openDeviceLink } from "./device-link";
import { NoiseResponder, type NoiseTransport } from "./noise";
import { sha256 } from "@noble/hashes/sha2.js";
import { base64, certPin, directTlsUrl, directUrl, frameObject, FrameReader, fromBase64, gatewayOrigin, linkAuthMessage, linkGatewayProofMessage, linkPrologue, MAX_LINK_CHUNK, readHello, rfc3339 } from "./protocol";
import { linkConnectHeaders } from "./gateway-leg";
import { readLinkEvent } from "../synced-sessions";

const scope = { gatewayOrigin: "https://gw.example", tenantId: "tenant-1", personId: "person-1", computerId: "11111111-1111-4111-8111-111111111111" };
const phoneKey = ed25519.keygen();
const computerKey = ed25519.keygen();
const verify = async (key: Uint8Array, message: Uint8Array, signature: Uint8Array) => ed25519.verify(signature, message, key);

type Computer = {
  socket: LinkSocket & { closedWith?: number };
  send(value: object): void;
  received: Record<string, unknown>[];
  drop(): void;
};

/**
 * A computer for the phone's link to talk to: Noise's responder, its own `auth`, `hello` once the phone's `auth`
 * verifies, and `onMessage` for what the test answers.
 */
function computer(options: { key?: Uint8Array; device?: string; id?: string; skipAuth?: boolean; onMessage?: (message: Record<string, unknown>, peer: Computer) => void; prologue?: Uint8Array } = {}): Computer {
  const responder = new NoiseResponder(options.prologue ?? linkPrologue(scope));
  const reader = new FrameReader();
  let transport: NoiseTransport | undefined;
  let phoneVerified = false;
  const deliver = (bytes: Uint8Array) => setTimeout(() => socket.readyState === 1 && socket.onmessage?.({ data: bytes.slice().buffer } as never), 0);
  const peer: Computer = {
    socket: undefined as never,
    received: [],
    send(value) {
      for (const frame of frameObject(value)) deliver(transport!.encrypt(frame));
    },
    drop() {
      socket.readyState = 3;
      socket.onclose?.({} as never);
    },
  };
  const socket: LinkSocket & { readyState: number; closedWith?: number } = {
    readyState: 0,
    onopen: null, onerror: null, onclose: null, onmessage: null,
    send(data) {
      const bytes = data instanceof Uint8Array ? data.slice() : new Uint8Array(data);
      setTimeout(() => {
        if (!transport) {
          responder.readMessage1(bytes);
          const second = responder.writeMessage2();
          transport = second.transport;
          deliver(second.message);
          if (!options.skipAuth) {
            const sig = ed25519.sign(linkAuthMessage("computer", transport.handshakeHash), options.key ?? computerKey.secretKey);
            peer.send({ type: "auth", device: options.device ?? "runner-1", computer: options.id ?? scope.computerId, sig: base64(sig) });
          } else peer.send({ type: "hello", name: "early" });
          return;
        }
        const message = reader.push(transport.decrypt(bytes));
        if (!message) return;
        peer.received.push(message);
        if (!phoneVerified && message.type === "auth") {
          phoneVerified = ed25519.verify(fromBase64(message.sig as string)!, linkAuthMessage("phone", transport.handshakeHash), phoneKey.publicKey) && message.device === "phone-1";
          if (phoneVerified) peer.send({ type: "hello", name: "Studio", generation: 3, capabilities: ["projects"], direct: ["ws://192.168.1.20:41234/v1/link", "ws://8.8.8.8:1/v1/link"], serverTime: "2026-12-04T10:00:00Z" });
          else peer.send({ type: "error", code: "auth_failed" });
          return;
        }
        options.onMessage?.(message, peer);
      }, 0);
    },
    close(code) {
      socket.closedWith = code;
      socket.readyState = 3;
    },
  };
  peer.socket = socket;
  setTimeout(() => {
    socket.readyState = 1;
    socket.onopen?.({} as never);
  }, 0);
  return peer;
}

const open = (peer: Computer, extra: Partial<Parameters<typeof openDeviceLink>[0]> = {}) => openDeviceLink({
  socket: peer.socket,
  scope,
  phone: { deviceId: "phone-1", sign: async (message) => ed25519.sign(message, phoneKey.secretKey) },
  computer: { runnerDeviceId: "runner-1", signingKey: computerKey.publicKey },
  verify,
  ...extra,
});

afterEach(() => {
  vi.useRealTimers();
});

describe("openDeviceLink", () => {
  it("shakes hands, proves both devices and reads the hello", async () => {
    const peer = computer();
    const link = await open(peer);
    expect(link.open).toBe(true);
    expect(link.hello).toEqual({ type: "hello", name: "Studio", generation: 3, capabilities: ["projects"], direct: ["ws://192.168.1.20:41234/v1/link"], serverTime: "2026-12-04T10:00:00Z", features: [] });
    // The phone offers resume; this computer does not, so sections 4 and 5 apply unchanged.
    expect(peer.received[0]).toMatchObject({ features: ["resume"] });
    expect(peer.received[0]).not.toHaveProperty("resume");
    expect(peer.received[0]).toMatchObject({ type: "auth", device: "phone-1" });
    link.close();
    expect(link.open).toBe(false);
  });

  it("says what kind of controller it is in auth only when told", async () => {
    const phone = computer();
    (await open(phone)).close();
    expect(phone.received[0]).not.toHaveProperty("client");
    const browser = computer();
    const sign = async (message: Uint8Array) => ed25519.sign(message, phoneKey.secretKey);
    (await open(browser, { phone: { deviceId: "phone-1", sign, client: "browser" } })).close();
    expect(browser.received[0]).toMatchObject({ type: "auth", device: "phone-1", client: "browser" });
  });

  it("asks to resume in auth, hears the computer's bye, and answers a probe", async () => {
    const peer = computer({ onMessage: (message, self) => { if (message.type === "ping") self.send({ type: "pong", t: message.t }); } });
    const link = await openLinkTransport({
      socket: peer.socket, scope,
      phone: { deviceId: "phone-1", sign: async (message) => ed25519.sign(message, phoneKey.secretKey) },
      computer: { runnerDeviceId: "runner-1", signingKey: computerKey.publicKey },
      verify, resume: { session: "abc", n: 9 },
    });
    expect(peer.received[0]).toMatchObject({ type: "auth", features: ["resume"], resume: { session: "abc", n: 9 } });
    await expect(link.probe(500)).resolves.toBe(true);
    const ended = new Promise<LinkError>((resolve) => link.onEnd(resolve));
    peer.send({ type: "bye", reason: "computer_sleeping" });
    await new Promise((resolve) => setTimeout(resolve, 5));
    peer.socket.onclose?.({ code: 4002 } as never);
    const error = await ended;
    expect(error.detail).toMatchObject({ bye: "computer_sleeping", code: 4002 });
    expect(endReason(error)).toBe("computer_sleeping");
  });

  it("reads an HTTP refusal's status from the platform's error", async () => {
    const socket: LinkSocket = { readyState: 0, onopen: null, onerror: null, onclose: null, onmessage: null, send() {}, close() {} };
    const opening = openLinkTransport({ socket, scope, phone: { deviceId: "p", sign: async () => new Uint8Array(64) }, computer: { runnerDeviceId: "r", signingKey: new Uint8Array(32) }, verify });
    socket.onerror?.({ message: "Expected HTTP 101 response but was '409 Conflict'" } as never);
    await expect(opening).rejects.toMatchObject({ kind: "refused", detail: { status: 409 } });
  });

  it("refuses a computer that signs with another key, names another device or another computer", async () => {
    for (const options of [{ key: ed25519.keygen().secretKey }, { device: "runner-2" }, { id: "22222222-2222-4222-8222-222222222222" }]) {
      const peer = computer(options);
      await expect(open(peer)).rejects.toMatchObject({ kind: "auth" });
      expect(peer.socket.closedWith).toBe(1008);
      // The phone told the computer why.
      await new Promise((resolve) => setTimeout(resolve, 5));
      expect(peer.received.some((message) => message.type === "error" && message.code === "auth_failed")).toBe(true);
    }
  });

  it("accepts a device the runner vouches for as on the same machine, with that device's own key", async () => {
    const cliKey = ed25519.keygen();
    const asked: string[] = [];
    const sameMachine = async (deviceId: string) => {
      asked.push(deviceId);
      return deviceId === "cli-1" ? cliKey.publicKey : undefined;
    };
    const computerPeer = { runnerDeviceId: "runner-1", signingKey: computerKey.publicKey, sameMachine };
    const link = await open(computer({ device: "cli-1", key: cliKey.secretKey }), { computer: computerPeer });
    expect(link.open).toBe(true);
    link.close();
    // A device not vouched for, and a vouched device that signs with another key, are refused.
    await expect(open(computer({ device: "cli-2", key: cliKey.secretKey }), { computer: computerPeer })).rejects.toMatchObject({ kind: "auth" });
    await expect(open(computer({ device: "cli-1" }), { computer: computerPeer })).rejects.toMatchObject({ kind: "auth" });
    // The runner itself needs no vouch.
    (await open(computer(), { computer: computerPeer })).close();
    expect(asked).toEqual(["cli-1", "cli-2", "cli-1"]);
  });

  it("accepts nothing but auth first", async () => {
    const peer = computer({ skipAuth: true });
    await expect(open(peer)).rejects.toMatchObject({ kind: "auth" });
  });

  it("fails the handshake on another prologue (another person, tenant, Gateway or computer)", async () => {
    const peer = computer({ prologue: linkPrologue({ ...scope, tenantId: "tenant-2" }) });
    await expect(open(peer)).rejects.toBeInstanceOf(LinkError);
  });

  it("a socket that never opens times out; one that closes first is refused", async () => {
    vi.useFakeTimers();
    const silent: LinkSocket = { readyState: 0, onopen: null, onerror: null, onclose: null, onmessage: null, send() {}, close() {} };
    const pending = open({ socket: silent } as Computer, { handshakeMs: 1000 });
    vi.advanceTimersByTime(1000);
    await expect(pending).rejects.toMatchObject({ kind: "timeout" });
    vi.useRealTimers();
    const closing: LinkSocket = { readyState: 0, onopen: null, onerror: null, onclose: null, onmessage: null, send() {}, close() {} };
    const refused = open({ socket: closing } as Computer);
    closing.onclose?.({} as never);
    await expect(refused).rejects.toMatchObject({ kind: "refused" });
  });

  it("carries a request and its reply, and a refusal", async () => {
    const peer = computer({ onMessage: (message, self) => {
      if (message.type !== "request") return;
      const request = message.request as { operation: { kind: string } };
      if (request.operation.kind === "nope") self.send({ type: "error", id: message.id, code: "refused", message: "Not here." });
      else self.send({ type: "reply", id: message.id, reply: { kind: "computerReply", result: { kind: "projects", projects: [] } } });
    } });
    const link = await open(peer);
    await expect(link.request({ operation: { kind: "describeProjects" } })).resolves.toEqual({ kind: "computerReply", result: { kind: "projects", projects: [] } });
    await expect(link.request({ operation: { kind: "nope" } })).rejects.toBeInstanceOf(LinkReplyError);
    link.close();
  });

  it("chunks an object past one Noise message both ways", async () => {
    const big = "x".repeat(MAX_LINK_CHUNK * 2 + 10);
    const peer = computer({ onMessage: (message, self) => {
      if (message.type === "request") self.send({ type: "reply", id: message.id, reply: { echo: (message.request as { text: string }).text } });
    } });
    const link = await open(peer);
    await expect(link.request({ text: big })).resolves.toEqual({ echo: big });
    link.close();
  });

  it("follows a command through its states", async () => {
    const peer = computer({ onMessage: (message, self) => {
      if (message.type !== "command") return;
      self.send({ type: "command.state", id: message.id, state: "claimed" });
      self.send({ type: "command.state", id: message.id, state: (message.action as { kind: string }).kind === "stop" ? "rejected" : "completed", reason: "done" });
    } });
    const link = await open(peer);
    const states: string[] = [];
    const sent = link.command({ threadId: "t1", action: { kind: "send", text: "hi" } }, (state) => states.push(state));
    await expect(sent.done).resolves.toEqual({ state: "completed", reason: "done" });
    expect(states).toEqual(["claimed", "completed"]);
    expect(peer.received.find((message) => message.type === "command")).toEqual({ type: "command", id: sent.id, threadId: "t1", action: { kind: "send", text: "hi" } });
    await expect(link.command({ threadId: "t1", action: { kind: "stop" } }).done).resolves.toMatchObject({ state: "rejected" });
    expect(sent.sent).toBe(true);
    // The same id again goes out as the same command: the computer's reservation dedupes it.
    const again = link.command({ id: sent.id, threadId: "t1", action: { kind: "send", text: "hi" } });
    expect(again.id).toBe(sent.id);
    await again.done;
    link.close();
    const closed = link.command({ threadId: "t1", action: { kind: "stop" } });
    expect(closed.sent).toBe(false);
    await expect(closed.done).rejects.toMatchObject({ kind: "closed" });
  });

  it("rejects what waits when the link drops, and says why once", async () => {
    const onClose = vi.fn();
    const peer = computer();
    const link = await open(peer, { onClose });
    const waiting = link.request({ operation: { kind: "describeProjects" } });
    const idle = link.idle();
    peer.drop();
    await expect(waiting).rejects.toMatchObject({ kind: "closed" });
    await idle;
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(link.open).toBe(false);
    await expect(link.request({})).rejects.toMatchObject({ kind: "closed" });
  });

  it("shares a watch between listeners and fans out events, summaries and control", async () => {
    const peer = computer({ onMessage: (message, self) => {
      if (message.type !== "watch") return;
      self.send({ type: "control", threadId: message.threadId, enabled: true });
      self.send({ type: "events", threadId: message.threadId, events: [{ seq: (message.after as number) + 1, at: 1 }, { nope: true }] });
      self.send({ type: "thread", threadId: message.threadId, title: "T", status: "running", lastSeq: 9, extra: 1 });
      self.send({ type: "newer-thing", threadId: message.threadId });
    } });
    const link = await open(peer);
    const first = { events: vi.fn(), thread: vi.fn(), control: vi.fn() };
    const unwatch = link.watch("t1", 4, first);
    await vi.waitFor(() => expect(first.thread).toHaveBeenCalled());
    expect(first.events).toHaveBeenCalledWith([{ seq: 5, at: 1 }]);
    expect(first.control).toHaveBeenCalledWith({ threadId: "t1", enabled: true });
    expect(first.thread).toHaveBeenCalledWith({ threadId: "t1", title: "T", status: "running", lastSeq: 9, extra: 1 });
    expect(link.control("t1")).toEqual({ threadId: "t1", enabled: true });

    // A second listener with a later start shares the watch and hears the last control state at once.
    const second = { control: vi.fn() };
    const unwatchSecond = link.watch("t1", 8, second);
    expect(second.control).toHaveBeenCalledWith({ threadId: "t1", enabled: true });
    expect(peer.received.filter((message) => message.type === "watch")).toHaveLength(1);
    unwatch();
    unwatchSecond();
    await vi.waitFor(() => expect(peer.received.at(-1)).toEqual({ type: "unwatch", threadId: "t1" }));
    link.close();
  });

  it("ends a watch the computer ends, telling its listeners, and watches again on request", async () => {
    const peer = computer({ onMessage: (message, self) => {
      if (message.type === "watch") self.send({ type: "error", threadId: message.threadId, code: "unknown_thread", message: "Not here yet." });
    } });
    const link = await open(peer);
    const error = vi.fn();
    const control = vi.fn();
    link.watch("t1", 3, { error });
    link.watch("t1", 3, { control });
    await vi.waitFor(() => expect(error).toHaveBeenCalledWith("unknown_thread", "Not here yet."));
    // The watch is gone: asking again sends it again.
    link.watch("t1", 3, { error });
    await vi.waitFor(() => expect(peer.received.filter((message) => message.type === "watch")).toHaveLength(2));
    // An error with no thread and no request is no one's.
    peer.send({ type: "error", code: "other", message: "x" });
    link.close();
  });

  it("pings after 15 s of silence, answers pings, and drops a link quiet for 45 s", async () => {
    let now = 0;
    const peer = computer({ onMessage: (message, self) => { if (message.type === "ping") self.send({ type: "pong", t: message.t }); } });
    const onClose = vi.fn();
    const link = await open(peer, { now: () => now, onClose, pingMs: 15, deadMs: 45 });
    now = 16;
    await vi.waitFor(() => expect(peer.received.some((message) => message.type === "ping" && message.t === 16)).toBe(true), { timeout: 500 });
    peer.send({ type: "ping", t: 7 });
    await vi.waitFor(() => expect(peer.received.some((message) => message.type === "pong" && message.t === 7)).toBe(true), { timeout: 500 });
    expect(link.open).toBe(true);
    now = 1000;
    await vi.waitFor(() => expect(onClose).toHaveBeenCalledWith(expect.objectContaining({ kind: "dead" })), { timeout: 500 });
  });
});

describe("protocol", () => {
  it("binds the prologue, auth and Gateway proof texts as the contract writes them", () => {
    expect(new TextDecoder().decode(linkPrologue(scope))).toBe("nexus-link-v1\nhttps://gw.example\ntenant-1\nperson-1\n11111111-1111-4111-8111-111111111111");
    const hash = new Uint8Array(32).fill(7);
    const auth = linkAuthMessage("phone", hash);
    expect(new TextDecoder().decode(auth.subarray(0, auth.length - 32))).toBe("nexus-link-auth-v1\nphone\n");
    expect(auth.subarray(auth.length - 32)).toEqual(hash);
    expect(linkGatewayProofMessage({ role: "connect", gatewayOrigin: "https://gw.example", computerId: "c", deviceId: "d", issuedAt: "2026-12-04T10:00:00Z" }))
      .toBe("nexus-link-gateway-v1\nconnect\nhttps://gw.example\nc\nd\n2026-12-04T10:00:00Z");
  });

  it("signs Gateway's proof headers", async () => {
    const headers = await linkConnectHeaders({ gatewayOrigin: "https://gw.example", computerId: "c", deviceId: "d", now: Date.UTC(2026, 11, 4, 10, 0, 0, 750), sign: async (message) => ed25519.sign(new TextEncoder().encode(message), phoneKey.secretKey) });
    expect(headers["x-nexus-device-id"]).toBe("d");
    expect(headers["x-nexus-link-issued-at"]).toBe("2026-12-04T10:00:00Z");
    const signed = new TextEncoder().encode("nexus-link-gateway-v1\nconnect\nhttps://gw.example\nc\nd\n2026-12-04T10:00:00Z");
    expect(ed25519.verify(fromBase64(headers["x-nexus-link-proof"]!)!, signed, phoneKey.publicKey)).toBe(true);
    expect(rfc3339(0)).toBe("1970-01-01T00:00:00Z");
  });

  it("reads Gateway's origin as a browser would", () => {
    expect(gatewayOrigin("https://GW.example/")).toBe("https://gw.example");
    expect(gatewayOrigin("https://gw.example:443/v1")).toBe("https://gw.example");
    expect(gatewayOrigin("http://localhost:8080")).toBe("http://localhost:8080");
    expect(() => gatewayOrigin("gw.example")).toThrow();
  });

  it("round-trips standard base64 with padding", () => {
    for (const length of [0, 1, 2, 3, 31, 64]) {
      const bytes = Uint8Array.from({ length }, (_, i) => (i * 37) & 255);
      const text = base64(bytes);
      expect(text).toBe(Buffer.from(bytes).toString("base64"));
      expect(fromBase64(text)).toEqual(bytes);
    }
    expect(fromBase64("not base64!")).toBeUndefined();
    expect(fromBase64("QQ===")).toBeUndefined();
  });

  it("refuses a long run of `=` without slowing down", () => {
    // A regex pad strip takes quadratic time on this text: 200 000 `=` and a letter, from a Gateway row.
    expect(fromBase64(`${"=".repeat(200_000)}A`)).toBeUndefined();
    expect(fromBase64(`QQ${"=".repeat(200_000)}`)).toBeUndefined();
  });

  it("keeps only private direct addresses", () => {
    expect(directUrl("ws://10.0.0.2:5000/v1/link")).toBeDefined();
    expect(directUrl("ws://172.20.1.1:5000/v1/link")).toBeDefined();
    expect(directUrl("ws://100.101.102.103:5000/v1/link")).toBeDefined();
    expect(directUrl("ws://[fd7a:115c:a1e0::1]:5000/v1/link")).toBeDefined();
    expect(directUrl("ws://[fe80::1]:5000/v1/link")).toBeDefined();
    expect(directUrl("ws://8.8.8.8:5000/v1/link")).toBeUndefined();
    expect(directUrl("wss://10.0.0.2:5000/v1/link")).toBeUndefined();
    expect(directUrl("ws://10.0.0.2:5000/other")).toBeUndefined();
    expect(directUrl("ws://evil.example:5000/v1/link")).toBeUndefined();
  });

  it("keeps only private wss:// addresses for the direct path over TLS", () => {
    expect(directTlsUrl("wss://10.0.0.2:5000/v1/link")).toBeDefined();
    expect(directTlsUrl("WSS://192.168.1.20:49200/v1/link")).toBeDefined();
    expect(directTlsUrl("wss://[fd7a:115c:a1e0::1]:5000/v1/link")).toBeDefined();
    expect(directTlsUrl("wss://[fe80::1%25en0]:5000/v1/link")).toBeDefined();
    expect(directTlsUrl("ws://10.0.0.2:5000/v1/link")).toBeUndefined();
    expect(directTlsUrl("wss://8.8.8.8:5000/v1/link")).toBeUndefined();
    expect(directTlsUrl("wss://10.0.0.2:0/v1/link")).toBeUndefined();
    expect(directTlsUrl("wss://computer.local:5000/v1/link")).toBeUndefined();
  });

  it("reads hello.directTls, and drops a malformed one without failing the hello", () => {
    // A pin as the computer writes it, derived here so no certificate-like constant sits in the tree.
    const pin = base64(sha256(new TextEncoder().encode("test certificate"))).replace(/=+$/, "").replace(/\+/g, "-").replace(/\//g, "_");
    expect(pin).toHaveLength(43);
    expect(certPin(pin)).toBe(pin);
    expect(certPin(`${pin}A`)).toBeUndefined();
    expect(certPin(pin.slice(0, 42))).toBeUndefined();
    expect(certPin(`${pin.slice(0, 42)}+`)).toBeUndefined();
    expect(certPin(`${pin.slice(0, 42)}B`)).toBeUndefined();
    const hello = (directTls: unknown) => readHello({ type: "hello", name: "Studio", direct: ["ws://10.0.0.2:5000/v1/link"], directTls });
    expect(hello({ cert: pin, urls: ["wss://10.0.0.2:5000/v1/link", "wss://8.8.8.8:5000/v1/link", "ws://10.0.0.3:5000/v1/link", 7] }).directTls)
      .toEqual({ cert: pin, urls: ["wss://10.0.0.2:5000/v1/link"] });
    for (const bad of [undefined, null, "x", [], { urls: ["wss://10.0.0.2:5000/v1/link"] }, { cert: "short", urls: ["wss://10.0.0.2:5000/v1/link"] }, { cert: pin }, { cert: pin, urls: "wss://10.0.0.2:5000/v1/link" }, { cert: pin, urls: ["wss://8.8.8.8:5000/v1/link"] }]) {
      const read = hello(bad);
      expect(read).not.toHaveProperty("directTls");
      expect(read.direct).toEqual(["ws://10.0.0.2:5000/v1/link"]);
    }
  });

  it("reads a link event as an opened history event", () => {
    const thread = { local_id: "l", title: "Fix it", project_name: "app", project_path: "/x", origin: { kind: "computer", computerId: scope.computerId, name: "Studio" } };
    const event = { kind: "text", text: "hi" };
    expect(readLinkEvent({ seq: 4, version: 1, at: 9, thread, event_json: JSON.stringify(event) })).toEqual({ seq: 4, at: 9, state: "open", event,
      thread: { localId: "l", title: "Fix it", projectName: "app", projectPath: "/x", origin: { kind: "computer", computerId: scope.computerId, name: "Studio" } } });
    expect(readLinkEvent({ seq: 5, at: 9, thread, event })).toMatchObject({ seq: 5, state: "open", event });
    expect(readLinkEvent({ seq: 6, at: 9 })).toEqual({ seq: 6, at: 9, state: "unreadable" });
  });

  it("frames a document in chunks and refuses a bad flag", () => {
    const frames = frameObject({ text: "y".repeat(MAX_LINK_CHUNK) });
    expect(frames).toHaveLength(2);
    expect(frames[0]![0]).toBe(1);
    expect(frames[1]![0]).toBe(0);
    const reader = new FrameReader();
    expect(reader.push(frames[0]!)).toBeUndefined();
    expect(reader.push(frames[1]!)).toEqual({ text: "y".repeat(MAX_LINK_CHUNK) });
    expect(() => new FrameReader().push(Uint8Array.of(2, 123, 125))).toThrow();
    expect(() => new FrameReader().push(Uint8Array.of(0, 91, 93))).toThrow();
  });
});
