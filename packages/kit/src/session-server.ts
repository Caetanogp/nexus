/**
 * The phone's (or a browser's) one socket to Gateway's session server, `GET /v1/computers/live`: every session of every
 * computer of the person, with history, live events, presence and steering.
 *
 * One socket at a time carries many watches. A watch outlives a socket: after a drop, the next socket asks again from
 * the last event it delivered (`watch` with `after`), so nothing is lost, and `watch_lagged` does the same. Commands and
 * requests carry an id; Gateway stores them by id, so a socket that drops before the answer sends them again with the
 * same id, and nothing runs twice. Reconnects follow device link section 10.3: 1 s doubling to 30 s with jitter, reset
 * once a socket stayed up 60 s, a refusal's `Retry-After` honoured; a network change dials a replacement.
 *
 * Some answers mean "use today's sealed path": an end-to-end org (409 or `end_to_end_org`), a Gateway with no session
 * store (503 or `session_server_unavailable`) or without the route (404). The state says `unavailable` then, and nothing is
 * retried until the foreground or a network change.
 */
import { LinkError, LinkReplyError, statusIn, uuid, type LinkEndDetail } from "./link/device-link";
import {
  DEVICE_APPROVAL_REQUIRED,
  END_TO_END_ORG,
  FINAL_COMMAND_STATES,
  readComputerChange,
  readServerCommandState,
  readServerControl,
  readServerError,
  readServerEvents,
  readServerHello,
  readServerThread,
  type ServerCommandState,
  type ServerComputer,
  type ServerControl,
  type ServerHello,
  type ServerSessionPage,
  type ServerThread,
  REMOTE_CONTROL_NOT_ENABLED,
  SESSION_NOT_FOUND,
  SESSION_SERVER_UNAVAILABLE,
  WATCH_LAGGED,
} from "./session-server-protocol";

/** What the client needs of a WebSocket: React Native's and the browser's fit. Text frames only. */
export interface ServerSocket {
  readonly readyState: number;
  onopen: ((event: never) => void) | null;
  onerror: ((event: never) => void) | null;
  onclose: ((event: never) => void) | null;
  onmessage: ((event: never) => void) | null;
  send(data: string): void;
  close(code?: number, reason?: string): void;
}

/** Why the client does not serve sessions now: fall back to the sealed path and the device link. */
export type UnavailableReason = "end_to_end_org" | "disabled" | "not_served";
/**
 * Why the client stopped for good until something changes: the person must act. `approval_required` is not
 * `revoked`: the device keeps its data, and a trusted device's approval lets it in on the next foreground.
 */
export type StoppedReason = "signed_out" | "revoked" | "forbidden" | "approval_required";

export type SessionServerState =
  | { kind: "idle" | "connecting" | "live" }
  | { kind: "retrying"; inMs: number }
  | { kind: "unavailable"; reason: UnavailableReason }
  | { kind: "stopped"; reason: StoppedReason };

export interface ServerWatchListener {
  events?: (events: Array<Record<string, unknown> & { seq: number }>) => void;
  thread?: (thread: ServerThread) => void;
  control?: (control: ServerControl) => void;
  /** Gateway ended the watch (an unknown session, or the server became unavailable): the watch is gone. */
  error?: (code: string, message: string) => void;
}

export interface SessionServerOptions {
  /** Opens a new socket with fresh proof headers (`sessionServerLiveHeaders`), not open yet or open. */
  open: () => ServerSocket | Promise<ServerSocket>;
  /**
   * Records this device's consent on Gateway (`PUT /v1/computers/consent`). Called once when Gateway refuses the socket
   * with 403 or `remote_control_not_enabled`; the socket is then tried once more. Without it, a 403 stops the client.
   */
  recordConsent?: () => Promise<void>;
  /**
   * One page of the person's sessions (`GET /v1/computers/sessions`). The socket's `hello` names no sessions, so the
   * list is read on each connect and on {@link SessionServerClient.refreshSessions}. Without it, only `thread`
   * messages fill the list.
   */
  listSessions?: (cursor?: string) => Promise<ServerSessionPage>;
  /** How long a request waits for its reply. */
  requestMs?: number;
  /** Tests: time, randomness and timers. */
  now?: () => number;
  random?: () => number;
  helloMs?: number;
  pingMs?: number;
  deadMs?: number;
}

const OPEN = 1;
/** Gateway's `hello` must come this soon after the socket opens. */
export const SERVER_HELLO_MS = 10_000;
/** The viewer pings after sending nothing this long. Gateway pings every 20 s. */
export const SERVER_PING_MS = 20_000;
/** A socket quiet this long is dead. */
export const SERVER_DEAD_MS = 45_000;
export const SERVER_REQUEST_MS = 30_000;
export const SERVER_BACKOFF_FIRST_MS = 1000;
export const SERVER_BACKOFF_MAX_MS = 30_000;
export const SERVER_STABLE_MS = 60_000;
/** After a network change, the old socket must answer a ping this soon, or it closes. */
export const SERVER_PROBE_MS = 3000;
const DEFAULT_RETRY_AFTER_MS = 30_000;
/** At most this many pages of sessions are read in one listing. */
export const SERVER_LIST_PAGES = 20;
/** After a request's `rejected` state, how long its `reply` may still come before the request fails without it. */
const REPLY_GRACE_MS = 1000;

/** The wait before attempt `failures` (0-based): 1 s × 2ⁿ up to 30 s, times a jitter in [0.5, 1.0]. */
export function serverBackoffMs(failures: number, random: () => number = Math.random): number {
  const base = Math.min(SERVER_BACKOFF_MAX_MS, SERVER_BACKOFF_FIRST_MS * 2 ** Math.min(failures, 15));
  return Math.round(base * (0.5 + random() * 0.5));
}

/** What an ended socket says: stop, fall back, or try again (after `retryAfterMs` when Gateway asked). */
export function classifyServerEnd(detail: LinkEndDetail & { error?: string }): { unavailable?: UnavailableReason; stopped?: StoppedReason; retryAfterMs?: number; notEnabled?: boolean } {
  // Gateway's words come before the close code: it closes an end-to-end organization's socket with 1008 too.
  const said = detail.error ?? detail.bye;
  if (said === END_TO_END_ORG) return { unavailable: "end_to_end_org" };
  // A refused upgrade shows only its status, so a 403 may be this too.
  if (said === REMOTE_CONTROL_NOT_ENABLED || detail.status === 403) return { stopped: "forbidden", notEnabled: true };
  if (said === SESSION_SERVER_UNAVAILABLE) return { unavailable: "disabled" };
  // Before the 409 below: a refusal that names this code is not an end-to-end organization.
  if (said === DEVICE_APPROVAL_REQUIRED) return { stopped: "approval_required" };
  if (said === "revoked") return { stopped: "revoked" };
  if (said === "signed_out") return { stopped: "signed_out" };
  switch (detail.status) {
    case 401: return { stopped: "signed_out" };
    case 404: return { unavailable: "not_served" };
    case 409: return { unavailable: "end_to_end_org" };
    case 429: return { retryAfterMs: detail.retryAfterMs ?? DEFAULT_RETRY_AFTER_MS };
    // A full Gateway copy sends `Retry-After`; a Gateway with no session store does not.
    case 503: return detail.retryAfterMs !== undefined ? { retryAfterMs: detail.retryAfterMs } : { unavailable: "disabled" };
  }
  if (detail.code === 1008) return { stopped: "signed_out" };
  return {};
}

/** `waiting`: Gateway does not hold the session yet; the watch goes again when its row arrives. */
type Watch = { computerId: string; sessionId: string; listeners: Set<ServerWatchListener>; after: number; delivered: number; control?: ServerControl; waiting?: boolean };
type Waiter = {
  message: Record<string, unknown>;
  command: boolean;
  resolve: (value: unknown) => void;
  reject: (error: Error) => void;
  timer?: ReturnType<typeof setTimeout>;
  onState?: (state: ServerCommandState, reason?: string) => void;
};
type Dialed = { socket: ServerSocket; hello: ServerHello; detail: LinkEndDetail & { error?: string } };

const watchKey = (computerId: string, sessionId: string) => `${computerId}\n${sessionId}`;

export class SessionServerClient {
  private current?: { socket: ServerSocket; detail: LinkEndDetail & { error?: string }; lastHeard: number; lastSent: number };
  private currentState: SessionServerState = { kind: "idle" };
  private everLive = false;
  private foreground = true;
  private closed = false;
  private failures = 0;
  /** Gateway's consent refusal was answered once (`recordConsent`) since the last `hello`. */
  private consentTried = false;
  private since = 0;
  private generation = 0;
  private retryTimer?: ReturnType<typeof setTimeout>;
  private tick?: ReturnType<typeof setInterval>;
  private offset = 0;
  private readonly watches = new Map<string, Watch>();
  private readonly waiters = new Map<string, Waiter>();
  private readonly presence = new Map<string, ServerComputer>();
  private readonly summaries = new Map<string, ServerThread>();
  /** The listing under way, and the sessions a `thread` message changed since it began: those keep the live word. */
  private listing?: { done: Promise<void>; changed: Set<string> };
  private readonly listeners = new Set<() => void>();
  private readonly now: () => number;
  private readonly random: () => number;

  constructor(private readonly options: SessionServerOptions) {
    this.now = options.now ?? Date.now;
    this.random = options.random ?? Math.random;
  }

  get state(): SessionServerState { return this.currentState; }

  /**
   * Whether sessions come from here: the socket is live, or it was live and is reconnecting (a drop does not send the
   * reader back to the sealed path). False before the first `hello`, and once Gateway said to fall back or stop.
   */
  get serves(): boolean {
    const kind = this.currentState.kind;
    return kind === "live" || (this.everLive && (kind === "connecting" || kind === "retrying"));
  }

  /** Gateway's clock now, from the last `hello`. */
  serverNow(): number { return this.now() + this.offset; }

  /** The person's computers, as the last `hello` and `computer` messages said. */
  computers(): ServerComputer[] { return [...this.presence.values()]; }
  computer(computerId: string): ServerComputer | undefined { return this.presence.get(computerId); }

  /** Every session Gateway announced, newest first. */
  threads(): ServerThread[] {
    return [...this.summaries.values()].sort((a, b) => (b.updatedAt ?? 0) - (a.updatedAt ?? 0));
  }
  thread(computerId: string, sessionId: string): ServerThread | undefined { return this.summaries.get(watchKey(computerId, sessionId)); }
  /** The computer a session runs on, when Gateway announced it. */
  computerOf(sessionId: string): string | undefined {
    for (const thread of this.summaries.values()) if (thread.sessionId === sessionId) return thread.computerId;
    return undefined;
  }

  /**
   * Reads the person's sessions again, every page: on connect, on pull-to-refresh, and for a session the list does not
   * name. A session missing from a full listing is gone (deleted while no socket was open). A call while one runs
   * shares it. Rejects with the read's error; the list then stays as it was.
   */
  refreshSessions(): Promise<void> {
    const list = this.options.listSessions;
    if (!list || this.closed) return Promise.resolve();
    if (this.listing) return this.listing.done;
    const changed = new Set<string>();
    const done = (async () => {
      const listed = new Map<string, ServerThread>();
      let cursor: string | undefined;
      let complete = false;
      for (let page = 0; page < SERVER_LIST_PAGES; page++) {
        const read = await list(cursor);
        for (const entry of read.sessions ?? []) {
          const thread = readServerThread(entry as Record<string, unknown>);
          if (thread) listed.set(watchKey(thread.computerId, thread.sessionId), thread);
        }
        if (!read.nextCursor) { complete = true; break; }
        cursor = read.nextCursor;
      }
      if (this.closed) return;
      if (complete) for (const key of [...this.summaries.keys()]) if (!listed.has(key) && !changed.has(key)) this.summaries.delete(key);
      for (const [key, thread] of listed) {
        if (!changed.has(key)) this.summaries.set(key, thread);
        this.rewatch(key);
      }
      this.changed();
    })().finally(() => { this.listing = undefined; });
    this.listing = { done, changed };
    return done;
  }

  /** Hears every change: the state, presence, and the sessions list. */
  subscribe(listener: () => void): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  /** Opens the socket (in the foreground) when none is open or waiting to open. */
  start() {
    if (this.closed || this.current || this.currentState.kind !== "idle") return;
    this.connect();
  }

  /**
   * The app came to the foreground (connect, and try again after a fallback) or left it (close, keep watches). The
   * client starts in the foreground, so the first call with `true` opens the socket.
   */
  setForeground(active: boolean) {
    if (this.foreground === active) {
      if (active) this.start();
      return;
    }
    this.foreground = active;
    if (!active) {
      this.generation++;
      clearTimeout(this.retryTimer);
      this.retryTimer = undefined;
      const current = this.current;
      this.current = undefined;
      this.stopTick();
      current?.socket.close(1000);
      this.setState({ kind: "idle" });
      return;
    }
    this.failures = 0;
    this.connect();
  }

  /**
   * The network changed: the live socket may be dead without knowing it. A replacement is dialled; when it says hello it
   * takes over. With no replacement, the old socket stays only if it answers a ping within {@link SERVER_PROBE_MS}.
   */
  networkChanged() {
    if (this.closed || !this.foreground) return;
    const old = this.current;
    if (!old) {
      this.failures = 0;
      this.connect();
      return;
    }
    const heardBefore = old.lastHeard;
    this.sendOn(old, { type: "ping", t: this.now() });
    const generation = this.generation;
    void this.dial((dialed) => {
      if (generation !== this.generation || this.closed || !this.foreground) return dialed.socket.close(1000);
      this.adopt(dialed);
    }).then(() => undefined, () => {
      setTimeout(() => {
        if (this.current === old && old.lastHeard === heardBefore) old.socket.close(4000);
      }, SERVER_PROBE_MS);
    });
  }

  /** Sign-out or another organization: the socket closes, and everything waiting is given up. */
  close() {
    this.closed = true;
    this.generation++;
    clearTimeout(this.retryTimer);
    this.stopTick();
    const current = this.current;
    this.current = undefined;
    current?.socket.close(1000);
    this.giveUp(new LinkError("closed"));
    this.watches.clear();
    this.setState({ kind: "idle" });
  }

  /**
   * Follows a session: the stored events after `after`, then live ones, its summary and its control state. Listeners on
   * one session share one watch. Returns the unwatch.
   */
  watch(computerId: string, sessionId: string, after: number, listener: ServerWatchListener): () => void {
    const key = watchKey(computerId, sessionId);
    let watch = this.watches.get(key);
    const fresh = !watch;
    if (!watch) {
      watch = { computerId, sessionId, listeners: new Set(), after, delivered: after };
      this.watches.set(key, watch);
    }
    watch.listeners.add(listener);
    if (!fresh && watch.control) listener.control?.(watch.control);
    // A second listener that needs an older backlog asks again; listeners keep events by `seq`, so a repeat is harmless.
    if (fresh || after < watch.delivered) {
      watch.after = Math.min(watch.after, after);
      watch.delivered = Math.min(watch.delivered, after);
      this.send({ type: "watch", computerId, sessionId, after });
    }
    return () => {
      const held = this.watches.get(key);
      if (!held?.listeners.delete(listener) || held.listeners.size) return;
      this.watches.delete(key);
      this.send({ type: "unwatch", computerId, sessionId });
    };
  }

  /** The last control state of a watched session. */
  control(computerId: string, sessionId: string): ServerControl | undefined {
    return this.watches.get(watchKey(computerId, sessionId))?.control;
  }

  /**
   * A command (send, stop, approve, …): `action` is the device link's JSON. `onState` hears each state; `done` resolves
   * with the final one. Until then it is sent again, with the same id, on each new socket. Pass the same `id` to send it
   * again yourself: Gateway answers with the stored state, and nothing runs twice.
   */
  command(input: { id?: string; computerId: string; sessionId: string; action: object }, onState?: (state: ServerCommandState, reason?: string) => void): { id: string; done: Promise<{ state: "completed" | "rejected" | "expired"; reason?: string }> } {
    const id = input.id ?? uuid();
    const done = this.track(id, { type: "command", id, computerId: input.computerId, sessionId: input.sessionId, action: input.action }, true, undefined, onState);
    return { id, done: done as Promise<{ state: "completed" | "rejected" | "expired"; reason?: string }> };
  }

  /** A computer request (the device link's JSON). Resolves with the computer's `reply`; rejects with `LinkReplyError` or `LinkError`. */
  request(computerId: string, request: object, options: { id?: string; timeoutMs?: number } = {}): Promise<unknown> {
    const id = options.id ?? uuid();
    return this.track(id, { type: "request", id, computerId, request }, false, options.timeoutMs ?? this.options.requestMs ?? SERVER_REQUEST_MS);
  }

  /** Stops waiting for a command or request here. Gateway keeps it; the same id can be followed again. */
  forget(id: string) {
    const waiter = this.waiters.get(id);
    if (!waiter) return;
    clearTimeout(waiter.timer);
    this.waiters.delete(id);
  }

  private track(id: string, message: Record<string, unknown>, command: boolean, timeoutMs?: number, onState?: Waiter["onState"]): Promise<unknown> {
    if (this.closed) return Promise.reject(new LinkError("closed"));
    const state = this.currentState;
    // Gateway said to use the sealed path: the caller sends it there instead.
    if (state.kind === "unavailable" || state.kind === "stopped") return Promise.reject(new LinkError("refused", undefined, state.reason));
    if (this.waiters.has(id)) return Promise.reject(new Error("This request is already waiting for the computer."));
    return new Promise((resolve, reject) => {
      const waiter: Waiter = { message, command, resolve, reject, ...(onState ? { onState } : {}) };
      if (timeoutMs !== undefined) waiter.timer = setTimeout(() => this.finish(id, { error: new LinkError("timeout") }), timeoutMs);
      this.waiters.set(id, waiter);
      this.send(message);
    });
  }

  private finish(id: string, outcome: { value: unknown } | { error: Error }) {
    const waiter = this.waiters.get(id);
    if (!waiter) return;
    clearTimeout(waiter.timer);
    this.waiters.delete(id);
    if ("value" in outcome) waiter.resolve(outcome.value);
    else waiter.reject(outcome.error);
  }

  private giveUp(error: Error) {
    for (const id of [...this.waiters.keys()]) this.finish(id, { error });
  }

  private setState(state: SessionServerState) {
    this.currentState = state;
    this.changed();
  }

  private changed() {
    for (const listener of [...this.listeners]) listener();
  }

  private send(message: Record<string, unknown>) {
    if (this.current) this.sendOn(this.current, message);
  }

  private sendOn(current: NonNullable<SessionServerClient["current"]>, message: Record<string, unknown>) {
    if (current.socket.readyState !== OPEN) return;
    try {
      current.socket.send(JSON.stringify(message));
      current.lastSent = this.now();
    } catch { /* Its close reconnects, and the message goes again. */ }
  }

  private connect() {
    if (this.closed || !this.foreground) return;
    clearTimeout(this.retryTimer);
    this.retryTimer = undefined;
    const generation = ++this.generation;
    this.setState({ kind: "connecting" });
    void this.dial((dialed) => {
      if (generation !== this.generation) return dialed.socket.close(1000);
      this.adopt(dialed);
    }).then(
      () => undefined,
      (detail: LinkEndDetail & { error?: string }) => {
        if (generation !== this.generation) return;
        this.ended(detail);
      },
    );
  }

  /**
   * Opens a socket and calls `onHello` once Gateway said hello, in the same turn, so no message after it is missed.
   * Rejects with what is known of why no hello came.
   */
  private dial(onHello: (dialed: Dialed) => void): Promise<void> {
    return new Promise((resolve, reject) => {
      const detail: LinkEndDetail & { error?: string } = {};
      let settled = false;
      let socket: ServerSocket | undefined;
      const fail = () => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        if (socket) {
          socket.onopen = socket.onmessage = socket.onerror = socket.onclose = null;
          try { socket.close(); } catch { /* Already closed. */ }
        }
        reject(detail);
      };
      const timer = setTimeout(fail, this.options.helloMs ?? SERVER_HELLO_MS);
      Promise.resolve().then(() => this.options.open()).then((opened) => {
        socket = opened;
        if (settled) return opened.close();
        opened.onerror = (event: never) => {
          const status = statusIn((event as { message?: unknown } | undefined)?.message);
          if (status) detail.status = status;
          const retryAfter = Number((event as { retryAfter?: unknown } | undefined)?.retryAfter);
          if (Number.isFinite(retryAfter) && retryAfter > 0) detail.retryAfterMs = retryAfter * 1000;
          fail();
        };
        opened.onclose = (event: never) => {
          const code = (event as { code?: unknown } | undefined)?.code;
          if (typeof code === "number") detail.code = code;
          fail();
        };
        opened.onmessage = (event: never) => {
          const message = parse((event as { data?: unknown }).data);
          if (!message || settled) return;
          if (message.type === "error") {
            detail.error = readServerError(message).code;
            return fail();
          }
          if (message.type === "bye") {
            detail.bye = typeof message.reason === "string" ? message.reason : undefined;
            return fail();
          }
          if (message.type !== "hello") return;
          settled = true;
          clearTimeout(timer);
          onHello({ socket: opened, hello: readServerHello(message), detail });
          resolve();
        };
      }, fail);
    });
  }

  /** A socket that said hello carries everything from now on; a socket it replaces closes. */
  private adopt(dialed: Dialed) {
    const previous = this.current;
    const at = this.now();
    const current = { socket: dialed.socket, detail: dialed.detail, lastHeard: at, lastSent: at };
    this.current = current;
    if (previous) {
      previous.socket.onclose = previous.socket.onmessage = previous.socket.onerror = null;
      previous.socket.close(1000);
    }
    const { socket } = dialed;
    socket.onmessage = (event: never) => {
      if (this.current !== current) return;
      current.lastHeard = this.now();
      const message = parse((event as { data?: unknown }).data);
      if (message) this.dispatch(current, message);
    };
    socket.onerror = () => undefined;
    socket.onclose = (event: never) => {
      const code = (event as { code?: unknown } | undefined)?.code;
      if (typeof code === "number") current.detail.code = code;
      if (this.current !== current) return;
      this.current = undefined;
      this.stopTick();
      this.ended(current.detail, this.now() - this.since >= SERVER_STABLE_MS);
    };
    const { hello } = dialed;
    if (hello.serverTime !== undefined) this.offset = hello.serverTime - this.now();
    this.presence.clear();
    for (const computer of hello.computers) this.presence.set(computer.computerId, computer);
    this.since = at;
    this.everLive = true;
    this.consentTried = false;
    this.startTick();
    // Every watch asks again from the last event it delivered; every command and request goes again under its id.
    for (const watch of this.watches.values()) {
      watch.waiting = false;
      this.sendOn(current, { type: "watch", computerId: watch.computerId, sessionId: watch.sessionId, after: watch.delivered });
    }
    for (const waiter of this.waiters.values()) this.sendOn(current, waiter.message);
    this.setState({ kind: "live" });
    // `hello` names computers only: the sessions come from the list, and `thread` messages keep it current.
    void this.refreshSessions().catch(() => undefined);
  }

  private ended(detail: LinkEndDetail & { error?: string }, stable = false) {
    const verdict = classifyServerEnd(detail);
    const record = this.options.recordConsent;
    if (verdict.notEnabled && record && !this.consentTried && !this.closed) {
      // Gateway has no record of this device's consent, which the person gave on it: record it, and try once more.
      this.consentTried = true;
      const generation = this.generation;
      this.setState({ kind: "connecting" });
      void record().then(
        () => { if (generation === this.generation) this.connect(); },
        // Gateway's refusal of the record says why: 409 `end_to_end_org` falls back to the sealed path.
        (error: unknown) => { if (generation === this.generation) this.ended(refusalOf(error) ?? detail); },
      );
      return;
    }
    if (verdict.unavailable || verdict.stopped) {
      const code = verdict.unavailable ?? verdict.stopped!;
      this.everLive = false;
      this.giveUp(new LinkError("refused", undefined, code));
      for (const watch of [...this.watches.values()]) for (const listener of [...watch.listeners]) listener.error?.(code, "");
      this.watches.clear();
      this.setState(verdict.unavailable ? { kind: "unavailable", reason: verdict.unavailable } : { kind: "stopped", reason: verdict.stopped! });
      return;
    }
    if (this.closed || !this.foreground) return this.setState({ kind: "idle" });
    if (stable && verdict.retryAfterMs === undefined) this.failures = 0;
    const inMs = verdict.retryAfterMs !== undefined ? verdict.retryAfterMs + Math.round(this.random() * 5000) : serverBackoffMs(this.failures, this.random);
    this.failures++;
    clearTimeout(this.retryTimer);
    this.retryTimer = setTimeout(() => {
      this.retryTimer = undefined;
      this.connect();
    }, inMs);
    this.setState({ kind: "retrying", inMs });
  }

  private startTick() {
    this.stopTick();
    const pingMs = this.options.pingMs ?? SERVER_PING_MS;
    const deadMs = this.options.deadMs ?? SERVER_DEAD_MS;
    this.tick = setInterval(() => {
      const current = this.current;
      if (!current) return;
      const at = this.now();
      if (at - current.lastHeard >= deadMs) return current.socket.close(4000);
      if (at - current.lastSent >= pingMs) this.sendOn(current, { type: "ping", t: at });
    }, Math.min(pingMs, deadMs) / 4);
  }

  private stopTick() {
    clearInterval(this.tick);
    this.tick = undefined;
  }

  private dispatch(current: NonNullable<SessionServerClient["current"]>, message: Record<string, unknown>) {
    const id = typeof message.id === "string" ? message.id : undefined;
    switch (message.type) {
      case "ping":
        this.sendOn(current, { type: "pong", t: message.t });
        return;
      case "computer": {
        const change = readComputerChange(message);
        if (!change) return;
        const held = this.presence.get(change.computerId);
        const kind = change.kind ?? held?.kind;
        this.presence.set(change.computerId, { computerId: change.computerId, name: change.name ?? held?.name ?? "", online: change.online, since: this.serverNow(), ...(kind ? { kind } : {}) });
        this.changed();
        return;
      }
      case "thread": {
        const thread = readServerThread(message);
        if (!thread) return;
        const key = watchKey(thread.computerId, thread.sessionId);
        // A live change, a deletion included, wins over a listing that started before it.
        this.listing?.changed.add(key);
        if (message.deleted === true) {
          // Gateway deleted the session and its events: it leaves the list, and its watch ends as Gateway ends one.
          this.summaries.delete(key);
          const watch = this.watches.get(key);
          this.watches.delete(key);
          for (const listener of [...(watch?.listeners ?? [])]) listener.error?.(SESSION_NOT_FOUND, "This session was deleted.");
          this.changed();
          return;
        }
        this.summaries.set(key, thread);
        this.rewatch(key);
        for (const listener of [...(this.watches.get(key)?.listeners ?? [])]) listener.thread?.(thread);
        this.changed();
        return;
      }
      case "events": {
        const read = readServerEvents(message);
        const watch = read ? this.watches.get(watchKey(read.computerId, read.sessionId)) : undefined;
        if (!read || !watch || !read.events.length) return;
        for (const event of read.events) if (event.seq > watch.delivered) watch.delivered = event.seq;
        for (const listener of [...watch.listeners]) listener.events?.(read.events);
        return;
      }
      case "control": {
        const control = readServerControl(message);
        const watch = control ? this.watches.get(watchKey(control.computerId, control.sessionId)) : undefined;
        if (!control || !watch) return;
        watch.control = control;
        for (const listener of [...watch.listeners]) listener.control?.(control);
        return;
      }
      case "command.state": {
        const waiter = id ? this.waiters.get(id) : undefined;
        const state = readServerCommandState(message.state);
        if (!id || !waiter || !state) return;
        const reason = typeof message.reason === "string" ? message.reason : undefined;
        if (!waiter.command) {
          // A request that ends without its `reply`: expired never got one. A rejected one may have a `reply` next.
          if (state !== "rejected" && state !== "expired") return;
          const ended = () => this.finish(id, { error: new LinkReplyError(state, reason ?? (state === "expired" ? "The computer did not answer in time." : "The computer did not take the request.")) });
          if (state === "expired") return ended();
          clearTimeout(waiter.timer);
          waiter.timer = setTimeout(ended, REPLY_GRACE_MS);
          return;
        }
        waiter.onState?.(state, reason);
        if (FINAL_COMMAND_STATES.has(state)) this.finish(id, { value: { state, ...(reason ? { reason } : {}) } });
        return;
      }
      case "reply":
        if (id && this.waiters.has(id) && !this.waiters.get(id)!.command) this.finish(id, { value: message.reply });
        return;
      case "error":
        return this.error(current, message);
      case "bye":
        current.detail.bye = typeof message.reason === "string" ? message.reason : undefined;
        return;
      default:
        // A newer Gateway's message: ignored.
        return;
    }
  }

  private error(current: NonNullable<SessionServerClient["current"]>, message: Record<string, unknown>) {
    const error = readServerError(message);
    if (error.id && this.waiters.has(error.id)) return this.finish(error.id, { error: new LinkReplyError(error.code, error.message ?? "") });
    if (error.code === END_TO_END_ORG || error.code === SESSION_SERVER_UNAVAILABLE || error.code === REMOTE_CONTROL_NOT_ENABLED || error.code === DEVICE_APPROVAL_REQUIRED) {
      current.detail.error = error.code;
      current.socket.close(1000);
      return;
    }
    if (!error.computerId || !error.sessionId) return;
    const key = watchKey(error.computerId, error.sessionId);
    const watch = this.watches.get(key);
    if (!watch) return;
    // Fell behind: the rest is stored, so ask again from the last event delivered.
    if (error.code === WATCH_LAGGED) return this.sendOn(current, { type: "watch", computerId: watch.computerId, sessionId: watch.sessionId, after: watch.delivered });
    // Not held yet: a session the phone just started has no row until the computer's first upload. The watch waits for
    // the row (`rewatch`); only a deleted row ends it.
    if (error.code === SESSION_NOT_FOUND) {
      watch.waiting = true;
      return;
    }
    this.watches.delete(key);
    for (const listener of [...watch.listeners]) listener.error?.(error.code, error.message ?? "");
  }

  /** Gateway now holds a session a watch waits for: the watch goes again. */
  private rewatch(key: string) {
    const watch = this.watches.get(key);
    if (!watch?.waiting) return;
    watch.waiting = false;
    this.send({ type: "watch", computerId: watch.computerId, sessionId: watch.sessionId, after: watch.delivered });
  }
}

/** An HTTP refusal (`CoreError`: a `status`, and Gateway's `code`) as an ended socket's detail; else `undefined`. */
function refusalOf(error: unknown): (LinkEndDetail & { error?: string }) | undefined {
  const { status, code } = (error ?? {}) as { status?: unknown; code?: unknown };
  if (typeof status !== "number") return undefined;
  return { status, ...(typeof code === "string" ? { error: code } : {}) };
}

function parse(data: unknown): Record<string, unknown> | undefined {
  if (typeof data !== "string") return undefined;
  try {
    const value = JSON.parse(data) as unknown;
    return value && typeof value === "object" && !Array.isArray(value) ? (value as Record<string, unknown>) : undefined;
  } catch {
    return undefined;
  }
}
