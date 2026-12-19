/**
 * Device link v1, the phone's end: an end-to-end encrypted link to one computer, direct on a private network or
 * through Gateway's blind relay.
 *
 * Two layers. A {@link LinkTransport} is one WebSocket: the Noise handshake (`noise.ts`), the Ed25519 `auth` exchange
 * over the handshake hash, the computer's `hello`, ping/pong, and why it ended (`bye`, a close code, an HTTP refusal).
 * A {@link LinkSession} is the conversation on top: computer requests, code commands, live sessions and control state.
 * With the computer's `resume` feature (section 10) a session outlives its transport: messages are numbered and acked,
 * what was not acked is kept, and a new transport that resumes the session re-sends it, so a dropped connection loses
 * nothing and nobody sees it. Without it, a new transport starts afresh: watches are sent again from their last event,
 * and a command with no result is unconfirmed (it keeps its id, so a resend cannot run it twice).
 *
 * Gateway, when it relays, sees ciphertext only.
 */
import { MAX_NOISE_MESSAGE, NoiseError, NoiseInitiator, type NoiseTransport } from "./noise";
import {
  base64,
  CLOSE_CODES,
  type CommandState,
  frameObject,
  FrameReader,
  fromBase64,
  type LinkClient,
  type LinkControl,
  type LinkHello,
  linkAuthMessage,
  linkPrologue,
  type LinkScope,
  type LinkThreadSummary,
  readCommandState,
  readControl,
  readHello,
  readLinkEvents,
  readThreadSummary,
  RESUME,
  UNNUMBERED,
} from "./protocol";

/** From the WebSocket's open to the computer's verified `auth` and its `hello`. */
export const LINK_HANDSHAKE_MS = 10_000;
/** A side pings after sending nothing for this long (section 10.3). */
export const LINK_PING_MS = 10_000;
/** This long without receiving anything, and the link is dead. */
export const LINK_DEAD_MS = 30_000;
/** How long one request or command may wait for its answer. */
export const LINK_REQUEST_MS = 30_000;
/** A link shakes hands again after a day. */
export const LINK_MAX_AGE_MS = 24 * 60 * 60 * 1000;
/** How long the computer keeps a session after its link drops: past this, the phone does not ask to resume it. */
export const RESUME_KEEP_MS = 120_000;
/** An ack goes out once this many numbered messages are unacked… */
export const ACK_EVERY = 32;
/** …or this long after the first unacked one arrived. */
export const ACK_DELAY_MS = 250;
/** What a side keeps unacked at most; past it the session is no longer resumable. */
export const MAX_UNACKED_MESSAGES = 1024;
export const MAX_UNACKED_BYTES = 8 * 1024 * 1024;

const OPEN = 1;
const CLOSED = 3;

/**
 * What the link needs of a WebSocket: React Native's and the browser's fit. Binary frames only; `binaryType` is set to
 * `arraybuffer`. A close event's `code`, and an error event's `message` (where the platform names an HTTP refusal's
 * status in it), say why a socket ended.
 */
export interface LinkSocket {
  readonly readyState: number;
  binaryType?: string;
  onopen: ((event: never) => void) | null;
  onerror: ((event: never) => void) | null;
  onclose: ((event: never) => void) | null;
  onmessage: ((event: never) => void) | null;
  send(data: ArrayBuffer | Uint8Array): void;
  close(code?: number, reason?: string): void;
}

/** What is known of why a link ended: the computer's `bye`, the close code, an HTTP refusal of the upgrade. */
export interface LinkEndDetail {
  bye?: string;
  code?: number;
  status?: number;
  retryAfterMs?: number;
}

/**
 * Why a link ended. `refused`: no handshake (the socket failed, or Gateway refused). `auth`: the other side is not who
 * it must be. `timeout`: no handshake or no answer in time. `dead`: 30 s of silence. `closed`: the socket closed, or
 * this side closed it. `protocol`: the computer broke the protocol. `detail` says more when it is known.
 */
export class LinkError extends Error {
  constructor(readonly kind: "refused" | "auth" | "timeout" | "dead" | "closed" | "protocol", message?: string, readonly code?: string, readonly detail: LinkEndDetail = {}) {
    super(message ?? LINK_MESSAGES[kind]);
    this.name = "LinkError";
  }
}

const LINK_MESSAGES: Record<LinkError["kind"], string> = {
  refused: "Couldn't reach the computer.",
  auth: "The computer's identity could not be verified.",
  timeout: "The computer did not answer in time.",
  dead: "The connection to the computer was lost.",
  closed: "The connection to the computer closed.",
  protocol: "The computer sent something this phone does not understand.",
};

/**
 * What the phone checks of the computer at `auth`: its runner device and that device's Ed25519 key. `sameMachine`
 * answers for any other device: its key when the runner vouches that it runs on the same machine and this phone
 * verified that vouch (`machine-devices.ts`), else `undefined`. Without it, only the runner device is accepted.
 */
export interface LinkPeer {
  runnerDeviceId: string;
  signingKey: Uint8Array;
  sameMachine?: (deviceId: string) => Promise<Uint8Array | undefined>;
}

/** A session to resume: its id and the highest message number this phone processed from the computer. */
export interface ResumeTicket {
  session: string;
  n: number;
}

export interface TransportOptions {
  socket: LinkSocket;
  scope: LinkScope;
  /**
   * This controller: its device id, and a signer with its Ed25519 key. The signer gets the bytes to sign, so a
   * browser signs with its non-extractable `CryptoKey` and no key bytes reach script. `client`, when
   * set, goes in `auth`: a browser sends `browser`.
   */
  phone: { deviceId: string; sign: (message: Uint8Array) => Promise<Uint8Array>; client?: LinkClient };
  /** The computer as this phone verified it (its signed record, a trusted device). */
  computer: LinkPeer;
  /** Ed25519 verification (`e2e.ts`'s on WebCrypto, or noble's). */
  verify: (signingKey: Uint8Array, message: Uint8Array, signature: Uint8Array) => Promise<boolean>;
  /** Offer the `resume` feature (section 10.1). On by default. */
  offerResume?: boolean;
  /** Ask to resume this session. */
  resume?: ResumeTicket;
  /** Tests only: a fixed ephemeral key, a clock and timers. */
  ephemeral?: Uint8Array;
  now?: () => number;
  handshakeMs?: number;
  pingMs?: number;
  deadMs?: number;
}

/** One WebSocket, after the handshake: it carries a session's messages and says how it ended. */
export interface LinkTransport {
  readonly hello: LinkHello;
  /** Whether the computer offers `resume`, and this phone offered it. */
  readonly resumes: boolean;
  readonly open: boolean;
  /** Sends one message. Throws `LinkError` `closed` when the socket is gone. */
  send(value: object): void;
  /** Hears each message after `hello`, in order; messages that came before are delivered at once. */
  listen(handler: (message: Record<string, unknown>) => void): void;
  /** Hears the end, once. */
  onEnd(handler: (error: LinkError) => void): void;
  /** Pings and resolves `true` when anything comes back within `timeoutMs`. */
  probe(timeoutMs: number): Promise<boolean>;
  close(code?: number): void;
}

/** An HTTP status in a platform's upgrade error text (iOS: "bad response code 409"; Android: "was '409 Conflict'"). */
export function statusIn(text: unknown): number | undefined {
  if (typeof text !== "string") return undefined;
  const match = /\b([45]\d\d)\b/.exec(text);
  return match ? Number(match[1]) : undefined;
}

function bytesOf(data: unknown): Uint8Array | undefined {
  if (data instanceof Uint8Array) return data;
  if (data instanceof ArrayBuffer) return new Uint8Array(data);
  if (ArrayBuffer.isView(data)) return new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
  return undefined;
}

/**
 * Shakes hands on `socket` (not open yet, or open) and resolves with the transport once the computer proved its
 * device and said hello. Rejects with {@link LinkError}; the socket is closed then.
 */
export function openLinkTransport(options: TransportOptions): Promise<LinkTransport> {
  const { socket, scope, phone, computer } = options;
  const now = options.now ?? Date.now;
  const pingMs = options.pingMs ?? LINK_PING_MS;
  const deadMs = options.deadMs ?? LINK_DEAD_MS;
  const offerResume = options.offerResume ?? true;
  socket.binaryType = "arraybuffer";

  const initiator = new NoiseInitiator(linkPrologue(scope), options.ephemeral ? { ephemeral: options.ephemeral } : {});
  let noise: NoiseTransport | undefined;
  const reader = new FrameReader();
  let phase: "socket" | "noise" | "auth" | "hello" | "open" | "ended" = "socket";
  let verified = false;
  let opened = 0;
  let lastHeard = now();
  let lastSent = now();
  let ticker: ReturnType<typeof setInterval> | undefined;
  let hello: LinkHello | undefined;
  let handler: ((message: Record<string, unknown>) => void) | undefined;
  const early: Record<string, unknown>[] = [];
  const enders: Array<(error: LinkError) => void> = [];
  const probes = new Set<(alive: boolean) => void>();
  const detail: LinkEndDetail = {};
  let queue = Promise.resolve();

  let settle!: { resolve: (transport: LinkTransport) => void; reject: (error: LinkError) => void };
  const ready = new Promise<LinkTransport>((resolve, reject) => { settle = { resolve, reject }; });
  const handshakeTimer = setTimeout(() => end(new LinkError("timeout")), options.handshakeMs ?? LINK_HANDSHAKE_MS);

  const sendObject = (value: object) => {
    if (!noise || socket.readyState !== OPEN || phase === "ended") throw new LinkError("closed");
    for (const frame of frameObject(value)) socket.send(noise.encrypt(frame));
    lastSent = now();
  };
  const ended = () => phase === "ended";

  function end(error: LinkError, code = error.kind === "auth" || error.kind === "protocol" ? 1008 : 1000) {
    if (phase === "ended") return;
    const wasOpen = phase === "open";
    phase = "ended";
    clearTimeout(handshakeTimer);
    clearInterval(ticker);
    for (const probe of probes) probe(false);
    probes.clear();
    if (socket.readyState !== CLOSED) {
      try { socket.close(code); } catch { /* Already closing. */ }
    }
    const final = error.detail === detail || !Object.keys(detail).length ? error : new LinkError(error.kind, error.message, error.code, { ...detail, ...error.detail });
    if (wasOpen) for (const onEnd of enders.splice(0)) onEnd(final);
    else settle.reject(final);
  }

  const failAuth = (message?: string) => {
    try { if (noise && socket.readyState === OPEN) sendObject({ type: "error", code: "auth_failed" }); } catch { /* Closing anyway. */ }
    end(new LinkError("auth", message));
  };

  const transport: LinkTransport = {
    get hello() { return hello!; },
    get resumes() { return offerResume && !!hello?.features.includes(RESUME); },
    get open() { return phase === "open" && socket.readyState === OPEN; },
    send: sendObject,
    listen(next) {
      handler = next;
      for (const message of early.splice(0)) next(message);
    },
    onEnd(next) {
      if (phase === "ended") return;
      enders.push(next);
    },
    probe(timeoutMs) {
      if (phase !== "open") return Promise.resolve(false);
      return new Promise((resolve) => {
        const done = (alive: boolean) => {
          clearTimeout(timer);
          probes.delete(done);
          resolve(alive);
        };
        const timer = setTimeout(() => done(false), timeoutMs);
        probes.add(done);
        try { sendObject({ type: "ping", t: now() }); } catch { done(false); }
      });
    },
    close: (code = 1000) => end(new LinkError("closed"), code),
  };

  async function handle(frame: Uint8Array) {
    if (phase === "ended") return;
    if (phase === "noise") {
      let keys: NoiseTransport;
      try {
        keys = initiator.readMessage2(frame).transport;
      } catch {
        return end(new LinkError("auth"));
      }
      noise = keys;
      phase = "auth";
      const signature = await phone.sign(linkAuthMessage("phone", keys.handshakeHash));
      if (ended()) return;
      sendObject({
        type: "auth", device: phone.deviceId, sig: base64(signature),
        ...(phone.client ? { client: phone.client } : {}),
        ...(offerResume ? { features: [RESUME] } : {}),
        ...(offerResume && options.resume ? { resume: { session: options.resume.session, n: options.resume.n } } : {}),
      });
      return;
    }
    if (!noise) return end(new LinkError("protocol"));
    let message: Record<string, unknown> | undefined;
    try {
      message = reader.push(noise.decrypt(frame));
    } catch (error) {
      return error instanceof NoiseError && phase !== "open" ? end(new LinkError("auth")) : end(new LinkError("protocol"));
    }
    if (!message) return;
    const type = message.type;
    if (!verified) {
      // Nothing but `auth` before it verifies; the computer's refusal ends the handshake.
      if (type === "error") return end(new LinkError("auth", typeof message.message === "string" ? message.message : undefined, typeof message.code === "string" ? message.code : undefined));
      if (type !== "auth") return failAuth();
      const signature = typeof message.sig === "string" ? fromBase64(message.sig) : undefined;
      if (typeof message.device !== "string" || message.computer !== scope.computerId || signature?.length !== 64) return failAuth();
      // The runner device, or a device the runner vouches for as on the same machine.
      const key = message.device === computer.runnerDeviceId ? computer.signingKey : await computer.sameMachine?.(message.device).catch(() => undefined);
      if (ended()) return;
      if (!key || !await options.verify(key, linkAuthMessage("computer", noise.handshakeHash), signature)) return failAuth();
      if (ended()) return;
      verified = true;
      phase = "hello";
      return;
    }
    if (type === "bye") {
      // Inside the link, so the computer's own word: it outranks whatever close code follows.
      if (typeof message.reason === "string") detail.bye = message.reason;
      return;
    }
    if (phase === "hello") {
      if (type === "error") return end(new LinkError("refused", typeof message.message === "string" ? message.message : undefined, typeof message.code === "string" ? message.code : undefined));
      if (type !== "hello") return;
      hello = readHello(message);
      phase = "open";
      clearTimeout(handshakeTimer);
      opened = now();
      ticker = setInterval(tick, Math.max(1, Math.min(1000, Math.floor(pingMs / 2))));
      settle.resolve(transport);
      return;
    }
    if (type === "ping") {
      try { sendObject({ type: "pong", t: message.t }); } catch { /* The close reaches the session. */ }
      return;
    }
    if (type === "pong") return;
    if (handler) handler(message);
    else early.push(message);
  }

  function tick() {
    if (phase !== "open") return;
    const at = now();
    if (at - lastHeard >= deadMs) return end(new LinkError("dead"));
    if (at - opened >= LINK_MAX_AGE_MS || (noise && Math.max(noise.counts.sent, noise.counts.received) >= 2 ** 32 - 16)) return end(new LinkError("closed"));
    if (at - lastSent >= pingMs) {
      try { sendObject({ type: "ping", t: at }); } catch { /* The close reaches the session. */ }
    }
  }

  socket.onopen = () => {
    if (phase !== "socket") return;
    phase = "noise";
    try {
      socket.send(initiator.writeMessage1());
    } catch {
      end(new LinkError("refused"));
    }
  };
  socket.onerror = (event: never) => {
    const status = statusIn((event as { message?: unknown } | undefined)?.message);
    if (status) detail.status = status;
    const retryAfter = Number((event as { retryAfter?: unknown } | undefined)?.retryAfter);
    if (Number.isFinite(retryAfter) && retryAfter > 0) detail.retryAfterMs = retryAfter * 1000;
    if (phase === "socket" || phase === "noise") end(new LinkError("refused"));
  };
  socket.onclose = (event: never) => {
    const code = (event as { code?: unknown } | undefined)?.code;
    if (typeof code === "number") detail.code = code;
    end(phase === "socket" || phase === "noise" ? new LinkError("refused") : new LinkError("closed"));
  };
  socket.onmessage = (event: never) => {
    const frame = bytesOf((event as { data?: unknown }).data);
    // Text frames are never used on the link.
    if (!frame) return end(new LinkError("protocol"));
    if (frame.length > MAX_NOISE_MESSAGE) return end(new LinkError("protocol"));
    lastHeard = now();
    for (const probe of probes) probe(true);
    probes.clear();
    queue = queue.then(() => handle(frame)).catch(() => end(new LinkError("protocol")));
  };
  if (socket.readyState === OPEN) socket.onopen?.(undefined as never);
  return ready;
}

/**
 * What a watch hears: events (plaintext objects with `seq`), the session's summary, and its control state. `error`:
 * the computer ended the watch (`unknown_thread`, `content_stays`, …); it is no longer in the session.
 */
export interface WatchListener {
  events?: (events: Array<Record<string, unknown> & { seq: number }>) => void;
  thread?: (summary: LinkThreadSummary) => void;
  control?: (control: LinkControl) => void;
  error?: (code: string, message: string) => void;
}

export interface DeviceLink {
  readonly hello: LinkHello;
  /** Whether the link carries messages now. */
  readonly open: boolean;
  /**
   * A computer request: `request` is the same JSON the phone seals for the mailbox. Resolves with the computer's
   * `reply`; rejects with {@link LinkError} (no reply, and the session could not resume) or {@link LinkReplyError}.
   */
  request(request: object, options?: { id?: string; timeoutMs?: number }): Promise<unknown>;
  /**
   * A code command (send, stop, approve). `onState` hears each state; the promise resolves with the final one,
   * `completed` or `rejected` (with the computer's reason). A link that ends and cannot resume rejects: the command may
   * have run. `sent`: the frame went out (false when the link was closed). Send the same action again with the same
   * `id`, and the computer's never-run-twice reservation keeps it from running twice.
   */
  command(input: { id?: string; threadId: string; action: object }, onState?: (state: CommandState, reason?: string) => void): { id: string; sent: boolean; done: Promise<{ state: "completed" | "rejected"; reason?: string }> };
  /**
   * Follows a session: the backlog after `after`, then live events, its summary when it changes, and its control
   * state. Several listeners on one session share one watch, and the watch outlives a transport. Returns the unwatch.
   */
  watch(threadId: string, after: number, listener: WatchListener): () => void;
  /** The last control state the computer sent for a session, if a watch is on it. */
  control(threadId: string): LinkControl | undefined;
  /** Resolves when no request or command waits for an answer. */
  idle(): Promise<void>;
  close(): void;
}

/** The computer answered a request or command with `error`. */
export class LinkReplyError extends Error {
  constructor(readonly code: string, message: string) {
    super(message || "The computer refused this request.");
    this.name = "LinkReplyError";
  }
}

type Waiter = { resolve: (value: unknown) => void; reject: (error: Error) => void; timer: ReturnType<typeof setTimeout>; onState?: (state: CommandState, reason?: string) => void; command: boolean };
type Watch = { listeners: Set<WatchListener>; control?: LinkControl; after: number; delivered: number };
type Sent = { n: number; message: Record<string, unknown>; bytes: number };

export function uuid(): string {
  const bytes = globalThis.crypto.getRandomValues(new Uint8Array(16));
  bytes[6] = (bytes[6]! & 15) | 64;
  bytes[8] = (bytes[8]! & 63) | 128;
  const hex = Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}

export interface SessionOptions {
  requestMs?: number;
  /** Hears the transport end. `resumable`: the session waits for a new transport that resumes it. */
  onEnd?: (error: LinkError, resumable: boolean) => void;
  now?: () => number;
}

/**
 * The phone's conversation with one computer, over one transport at a time (section 5, numbered and resumable per
 * section 10 when the computer offers it). Requests, commands and watches live here, not on a transport.
 */
export class LinkSession implements DeviceLink {
  private transport?: LinkTransport;
  private currentHello?: LinkHello;
  private resumeFeature = false;
  private sessionId?: string;
  /** Numbering: the last number sent, and the last processed from the computer. */
  private sentN = 0;
  private processedN = 0;
  private unacked: Sent[] = [];
  private unackedBytes = 0;
  /** The computer's numbered messages processed since the last ack. */
  private toAck = 0;
  private ackTimer?: ReturnType<typeof setTimeout>;
  private resumable = true;
  private detachedAt?: number;
  private expiry?: ReturnType<typeof setTimeout>;
  private closed = false;
  private readonly waiters = new Map<string, Waiter>();
  private readonly watches = new Map<string, Watch>();
  private readonly idlers: Array<() => void> = [];
  private readonly requestMs: number;
  private readonly now: () => number;

  constructor(private readonly options: SessionOptions = {}) {
    this.requestMs = options.requestMs ?? LINK_REQUEST_MS;
    this.now = options.now ?? Date.now;
  }

  get hello(): LinkHello { return this.currentHello!; }
  get open(): boolean { return !this.closed && !!this.transport?.open; }
  /** The current transport, while one is attached. */
  get current(): LinkTransport | undefined { return this.transport; }

  /** What a new transport asks to resume, when the computer may still hold this session. */
  ticket(): ResumeTicket | undefined {
    if (this.closed || !this.resumeFeature || !this.sessionId || !this.resumable) return undefined;
    if (this.detachedAt !== undefined && this.now() - this.detachedAt >= RESUME_KEEP_MS) return undefined;
    return { session: this.sessionId, n: this.processedN };
  }

  /**
   * Carries the session on `transport` from now on. A transport that resumed it re-sends what the computer had not
   * processed; any other starts afresh: watches are sent again from their last event, and what waited for an answer is
   * given up (a command as unconfirmed). A transport already attached is let go without ending the session.
   */
  attach(transport: LinkTransport) {
    if (this.closed) {
      transport.close();
      return;
    }
    const previous = this.transport;
    this.transport = transport;
    this.currentHello = transport.hello;
    clearTimeout(this.expiry);
    this.expiry = undefined;
    this.detachedAt = undefined;
    const hello = transport.hello;
    const resumed = transport.resumes && this.resumeFeature && hello.resumed === true && !!this.sessionId && hello.session === this.sessionId;
    transport.onEnd((error) => this.ended(transport, error));
    if (resumed) {
      const theirs = hello.n ?? 0;
      this.dropAcked(theirs);
      // Listen first: the computer's replay may already be on its way.
      transport.listen((message) => this.receive(transport, message));
      for (const sent of [...this.unacked]) {
        try { transport.send(sent.message); } catch { break; }
      }
      // The computer kept its watches; the ones changed meanwhile are sent now.
      for (const threadId of this.changedWatches) {
        const watch = this.watches.get(threadId);
        this.send(watch ? { type: "watch", threadId, after: watch.delivered } : { type: "unwatch", threadId });
      }
    } else {
      const fresh = previous !== undefined || this.sessionId !== undefined || this.everAttached;
      this.resumeFeature = transport.resumes;
      this.sessionId = transport.resumes ? hello.session : undefined;
      this.sentN = 0;
      this.processedN = 0;
      this.unacked = [];
      this.unackedBytes = 0;
      this.toAck = 0;
      clearTimeout(this.ackTimer);
      this.ackTimer = undefined;
      this.resumable = true;
      if (fresh) this.giveUp(new LinkError("closed"));
      transport.listen((message) => this.receive(transport, message));
      // The computer starts with no watches: ask again, each from the last event it delivered.
      for (const [threadId, watch] of this.watches) this.send({ type: "watch", threadId, after: Math.max(watch.after, watch.delivered) });
    }
    this.changedWatches.clear();
    this.everAttached = true;
    if (previous && previous !== transport) previous.close();
  }
  private everAttached = false;

  /** Closes the transport gracefully (an ack first) and keeps the session for a resume. */
  suspend(code = 1000) {
    const transport = this.transport;
    if (!transport) return;
    this.flushAck();
    this.transport = undefined;
    this.detached(new LinkError("closed"));
    transport.close(code);
  }

  request(request: object, requestOptions: { id?: string; timeoutMs?: number } = {}): Promise<unknown> {
    const id = requestOptions.id ?? uuid();
    return this.track(id, { type: "request", id, request }, requestOptions.timeoutMs ?? this.requestMs, false);
  }

  command(input: { id?: string; threadId: string; action: object }, onState?: (state: CommandState, reason?: string) => void) {
    const id = input.id ?? uuid();
    let sent = false;
    const done = this.track(id, { type: "command", id, threadId: input.threadId, action: input.action }, this.requestMs, true, onState, () => { sent = true; }) as Promise<{ state: "completed" | "rejected"; reason?: string }>;
    return { id, sent, done };
  }

  watch(threadId: string, after: number, listener: WatchListener): () => void {
    let watch = this.watches.get(threadId);
    const fresh = !watch;
    if (!watch) {
      watch = { listeners: new Set(), after, delivered: after };
      this.watches.set(threadId, watch);
    }
    watch.listeners.add(listener);
    if (!fresh && watch.control) listener.control?.(watch.control);
    // A second listener that needs an older backlog asks again; listeners keep events by `seq`, so a repeat is harmless.
    if (fresh || after < watch.after) {
      watch.after = Math.min(watch.after, after);
      if (watch.delivered > after) watch.delivered = after;
      // Between transports the change waits: the next transport sends it (`attach`).
      if (this.open) this.send({ type: "watch", threadId, after });
      else this.changedWatches.add(threadId);
    }
    return () => {
      const current = this.watches.get(threadId);
      if (!current?.listeners.delete(listener) || current.listeners.size) return;
      this.watches.delete(threadId);
      if (this.open) this.send({ type: "unwatch", threadId });
      else this.changedWatches.add(threadId);
    };
  }

  /** Watches added or dropped while no transport carried the session. */
  private readonly changedWatches = new Set<string>();

  control(threadId: string): LinkControl | undefined {
    return this.watches.get(threadId)?.control;
  }

  idle(): Promise<void> {
    return this.waiters.size ? new Promise<void>((resolve) => this.idlers.push(resolve)) : Promise.resolve();
  }

  /** Ends the session for good: an ack, then the transport closes. Nothing resumes it. */
  close() {
    if (this.closed) return;
    this.flushAck();
    this.closed = true;
    const transport = this.transport;
    this.transport = undefined;
    clearTimeout(this.expiry);
    this.giveUp(new LinkError("closed"));
    this.watches.clear();
    transport?.close();
  }

  /**
   * Numbers and keeps a message (with `resume`), then sends it on the current transport. `sent`: it went out; `kept`:
   * it did not, but a resume will send it; `lost`: neither.
   */
  private send(message: Record<string, unknown>): "sent" | "kept" | "lost" {
    let kept = false;
    if (this.resumeFeature && !UNNUMBERED.has(String(message.type))) {
      const numbered = { ...message, n: ++this.sentN };
      if (this.resumable) {
        const bytes = JSON.stringify(numbered).length;
        this.unacked.push({ n: numbered.n, message: numbered, bytes });
        this.unackedBytes += bytes;
        kept = true;
        if (this.unacked.length > MAX_UNACKED_MESSAGES || this.unackedBytes > MAX_UNACKED_BYTES) {
          // Too much unacked: keep going, but the next reconnect will not resume.
          this.resumable = false;
          this.unacked = [];
          this.unackedBytes = 0;
          kept = false;
        }
      }
      message = numbered;
    }
    if (this.transport?.open) {
      try {
        this.transport.send(message);
        return "sent";
      } catch { /* Kept for a resume, or lost. */ }
    }
    return kept ? "kept" : "lost";
  }

  private dropAcked(n: number) {
    while (this.unacked.length && this.unacked[0]!.n <= n) this.unackedBytes -= this.unacked.shift()!.bytes;
  }

  private flushAck() {
    clearTimeout(this.ackTimer);
    this.ackTimer = undefined;
    if (!this.resumeFeature || !this.toAck || !this.transport?.open) return;
    this.toAck = 0;
    try { this.transport.send({ type: "ack", n: this.processedN }); } catch { /* The end reaches the session. */ }
  }

  private receive(transport: LinkTransport, message: Record<string, unknown>) {
    if (transport !== this.transport) return;
    if (message.type === "ack") {
      if (typeof message.n === "number") this.dropAcked(message.n);
      return;
    }
    if (this.resumeFeature && typeof message.n === "number") {
      const n = message.n;
      if (n <= this.processedN) return; // A replay of what was processed: dropped.
      if (n !== this.processedN + 1) {
        // A gap is a protocol error: close and resume.
        transport.close(4000);
        return;
      }
      this.processedN = n;
      this.toAck++;
      if (this.toAck >= ACK_EVERY) this.flushAck();
      else this.ackTimer ??= setTimeout(() => this.flushAck(), ACK_DELAY_MS);
    }
    this.dispatch(message);
  }

  private ended(transport: LinkTransport, error: LinkError) {
    if (transport !== this.transport) return;
    this.transport = undefined;
    this.detached(error);
  }

  private detached(error: LinkError) {
    clearTimeout(this.ackTimer);
    this.ackTimer = undefined;
    const resumable = !!this.ticketAt(this.now());
    if (resumable) {
      // Waits for a transport that resumes the session; past the computer's keep time, nothing will.
      this.detachedAt = this.now();
      clearTimeout(this.expiry);
      this.expiry = setTimeout(() => { if (!this.transport) this.giveUp(new LinkError("closed")); }, RESUME_KEEP_MS);
    } else {
      this.giveUp(error);
    }
    this.options.onEnd?.(error, resumable);
  }

  private ticketAt(at: number) {
    return !this.closed && this.resumeFeature && !!this.sessionId && this.resumable && (this.detachedAt === undefined || at - this.detachedAt < RESUME_KEEP_MS);
  }

  /** What waited for an answer gets none: a command is unconfirmed (its caller keeps the id), a request fails. */
  private giveUp(error: LinkError) {
    for (const [id, waiter] of this.waiters) {
      clearTimeout(waiter.timer);
      waiter.reject(error);
      this.waiters.delete(id);
    }
    this.checkIdle();
  }

  private checkIdle() {
    if (this.waiters.size) return;
    for (const idle of this.idlers.splice(0)) idle();
  }

  private track(id: string, message: Record<string, unknown>, timeoutMs: number, command: boolean, onState?: Waiter["onState"], onSent?: () => void): Promise<unknown> {
    if (!this.open) return Promise.reject(new LinkError("closed"));
    if (this.waiters.has(id)) return Promise.reject(new Error("This request is already waiting for the computer."));
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => this.finish(id, { error: new LinkError("timeout") }), timeoutMs);
      this.waiters.set(id, { resolve, reject, timer, command, ...(onState ? { onState } : {}) });
      // Kept for a resume counts as sent: the computer may receive it, so it must not be sent anew under another id.
      if (this.send(message) !== "lost") onSent?.();
      else this.finish(id, { error: new LinkError("closed") });
    });
  }

  private finish(id: string, outcome: { value: unknown } | { error: Error }) {
    const waiter = this.waiters.get(id);
    if (!waiter) return;
    clearTimeout(waiter.timer);
    this.waiters.delete(id);
    if ("value" in outcome) waiter.resolve(outcome.value);
    else waiter.reject(outcome.error);
    this.checkIdle();
  }

  private dispatch(message: Record<string, unknown>) {
    const id = typeof message.id === "string" ? message.id : undefined;
    switch (message.type) {
      case "reply":
        if (id && !this.waiters.get(id)?.command) this.finish(id, { value: message.reply });
        return;
      case "command.state": {
        const waiter = id ? this.waiters.get(id) : undefined;
        const state = readCommandState(message.state);
        if (!id || !waiter?.command || !state) return;
        const reason = typeof message.reason === "string" ? message.reason : undefined;
        waiter.onState?.(state, reason);
        if (state !== "claimed") this.finish(id, { value: { state, ...(reason ? { reason } : {}) } });
        else {
          // Claimed: the computer runs it now; the result may take as long as the action does.
          clearTimeout(waiter.timer);
          waiter.timer = setTimeout(() => this.finish(id, { error: new LinkError("timeout") }), this.requestMs * 4);
        }
        return;
      }
      case "events": {
        const watch = typeof message.threadId === "string" ? this.watches.get(message.threadId) : undefined;
        const events = readLinkEvents(message.events);
        if (!watch || !events.length) return;
        for (const event of events) if (event.seq > watch.delivered) watch.delivered = event.seq;
        for (const listener of [...watch.listeners]) listener.events?.(events);
        return;
      }
      case "thread": {
        const summary = readThreadSummary(message);
        const watch = summary ? this.watches.get(summary.threadId) : undefined;
        if (!watch || !summary) return;
        for (const listener of [...watch.listeners]) listener.thread?.(summary);
        return;
      }
      case "control": {
        const control = readControl(message);
        const watch = control ? this.watches.get(control.threadId) : undefined;
        if (!watch || !control) return;
        watch.control = control;
        for (const listener of [...watch.listeners]) listener.control?.(control);
        return;
      }
      case "error": {
        const code = typeof message.code === "string" ? message.code : "error";
        const text = typeof message.message === "string" ? message.message : "";
        if (id && this.waiters.has(id)) return this.finish(id, { error: new LinkReplyError(code, text) });
        // An error about a watch names its thread (section 10.8): the computer no longer serves it, so the watch ends
        // here too (a resume will not send it again), and its listeners decide what follows (watch again, or Gateway).
        const threadId = typeof message.threadId === "string" ? message.threadId : undefined;
        const watch = threadId ? this.watches.get(threadId) : undefined;
        if (!watch || !threadId) return;
        this.watches.delete(threadId);
        this.changedWatches.delete(threadId);
        for (const listener of [...watch.listeners]) listener.error?.(code, text);
        return;
      }
      default:
        // A newer computer's message: ignored.
        return;
    }
  }
}

/** Why a link ended, from what is known, `bye` first: the computer's word outranks a close code. */
export function endReason(error: LinkError): string | undefined {
  const { bye, code } = error.detail;
  if (bye) return bye;
  if (code !== undefined && CLOSE_CODES[code]) return CLOSE_CODES[code];
  return undefined;
}

export interface OpenLinkOptions extends TransportOptions {
  /** Hears the link end after it opened, once, with why. */
  onClose?: (error: LinkError) => void;
  requestMs?: number;
}

/**
 * One transport and a new session on it: the link as section 5 describes it, with resume offered. For a session that
 * outlives its transports, open transports with {@link openLinkTransport} and attach them to a {@link LinkSession}.
 */
export async function openDeviceLink(options: OpenLinkOptions): Promise<DeviceLink> {
  const transport = await openLinkTransport(options);
  let session!: LinkSession;
  session = new LinkSession({
    ...(options.requestMs !== undefined ? { requestMs: options.requestMs } : {}),
    ...(options.now ? { now: options.now } : {}),
    onEnd: (error) => {
      // A single link: nothing will resume it, so what waits is given up now.
      session.close();
      options.onClose?.(error);
    },
  });
  session.attach(transport);
  return session;
}
