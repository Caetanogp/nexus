/**
 * The phone's device links (device link v1, `@nexus/kit/link/device-link`): one link session per computer, carried by
 * one transport at a time, open while a computer screen or session uses it and the app is in the foreground.
 *
 * One supervisor per computer opens and reopens transports. Opening races the direct address that last worked against
 * Gateway's relay; the first handshake wins and the other closes. On the relay, the computer's `hello` names its direct
 * addresses: the phone tries each for 2 s and moves to the first that answers. Which addresses depends on the platform's
 * direct path ({@link DirectPath}): `ws` dials `hello.direct` (`ws://`, iOS); `tls` dials only `hello.directTls`
 * (`wss://` with the computer's certificate pinned, section 10.9, Android), never `ws://`, and stays on the relay when
 * the computer sent no `directTls`; `off` stays on the relay. The direct address that answered is remembered as
 * `{url, cert}`. Every transport after the first asks to resume the session (section 10), so a dropped connection
 * loses nothing. A transport that drops is reopened with
 * backoff (1 s, doubling to 30 s, jittered, reset once a link stayed up 60 s; a refusal's `Retry-After` is honoured).
 * On a network change, the live transport is pinged (3 s) while a resuming replacement is dialled. A replacement that
 * opens always takes over: the computer moves a resumed session to its newest link and closes the old one with
 * `replaced`. With no replacement, the live transport stays only if it answered. Going to the background closes
 * transports gracefully; the foreground resumes.
 *
 * Each computer has a state for the screens: `direct`, `relay`, `connecting`, `asleep`, `offline`, or `error` with a
 * reason, from the computer's `bye`, its close codes, the relay's, and Gateway's refusals (section 10.4).
 *
 * Callers never hold a transport: they ask this for requests, commands and watches by computer.
 *
 * Pure TypeScript with no React Native import, so vitest runs it. `use-computer-links.ts` gives it the platform.
 */
import { endReason, LinkError, type LinkPeer, LinkSession, type LinkSocket, type LinkTransport, openLinkTransport, type TransportOptions, type WatchListener } from "@nexus/kit/link/device-link";
import { linkConnectHeaders } from "@nexus/kit/link/gateway-leg";
import { certPin, type CommandState, directTlsUrl, directUrl, type LinkHello, type LinkScope, RELAY_CLOSE_CODES } from "@nexus/kit/link/protocol";

/**
 * Which direct path this platform dials. `ws`: `hello.direct`'s `ws://` addresses (iOS allows cleartext to private
 * networks). `tls`: only `hello.directTls`'s `wss://` addresses, each with the computer's certificate pin (Android
 * refuses cleartext; section 10.9). `off`: the relay only.
 */
export type DirectPath = "ws" | "tls" | "off";

/** A direct address as the phone dials and remembers it: the URL, and for `tls` the computer's certificate pin. */
export interface DirectTarget {
  url: string;
  cert?: string;
}

/**
 * The direct addresses a `hello` offers on this path, in the computer's order. `tls` skips link-local IPv6 (`fe80::/10`,
 * which needs a `%25` zone to dial) and is empty when the computer sent no `directTls`.
 */
export function directTargets(hello: LinkHello, path: DirectPath): DirectTarget[] {
  if (path === "ws") return hello.direct.map((url) => ({ url }));
  if (path !== "tls" || !hello.directTls) return [];
  const { cert, urls } = hello.directTls;
  return urls.filter((url) => !linkLocal(url)).map((url) => ({ url, cert }));
}

/** Whether a remembered address may be dialled on this path: `tls` needs a pin and a `wss://` address, `ws` a `ws://` one. */
export function dialable(target: DirectTarget | undefined, path: DirectPath): target is DirectTarget {
  if (!target) return false;
  if (path === "ws") return !!directUrl(target.url);
  return path === "tls" && !!certPin(target.cert) && !!directTlsUrl(target.url) && !linkLocal(target.url);
}

/** A remembered address as the store holds it: `{url, cert?}`, or a plain URL string from before section 10.9. */
export function readRemembered(value: unknown): DirectTarget | undefined {
  if (typeof value === "string") return { url: value };
  if (!value || typeof value !== "object") return undefined;
  const { url, cert } = value as { url?: unknown; cert?: unknown };
  if (typeof url !== "string") return undefined;
  return typeof cert === "string" ? { url, cert } : { url };
}

function linkLocal(url: string): boolean {
  return /^wss?:\/\/\[(?:fe[89ab][0-9a-f]?:|[^\]]*%)/i.test(url);
}

/** The supervisor's own progress: `live` with a transport, `connecting`, `offline` after a failed attempt, `idle`. */
export type LinkStatus = "idle" | "connecting" | "live" | "offline";

/** Why a computer can't be reached, in terms the screens put in words (`computer-status.ts` `linkStateText`). */
export type LinkProblem =
  | "revoked" | "remote_control_off" | "policy" | "computer_signed_out" | "taken_over" | "access_ended" | "phone_signed_out"
  | "forbidden" | "not_found" | "auth" | "approval_required" | "not_allowed";

/** A computer's link as the person sees it (section 10.4). */
export type LinkState =
  | { kind: "direct" | "relay" | "connecting" | "asleep" | "offline" }
  | { kind: "error"; reason: LinkProblem };

/** What the phone needs to open a link to one computer: who it is, how it signs, and the computer it verified. */
export interface LinkPeerInfo {
  scope: LinkScope;
  deviceId: string;
  /** Ed25519 over bytes (the link's `auth`) and over text (Gateway's proof). */
  sign: (message: Uint8Array) => Promise<Uint8Array>;
  signText: (message: string) => Promise<Uint8Array>;
  computer: LinkPeer;
}

/**
 * Gateway's session server, when it serves this phone (`session-server-carrier.ts`). It carries every computer it
 * knows: requests, commands, control state and watches go through it, and a computer it knows counts as live. A direct
 * link (on a private network) stays the faster path for requests and commands while it is up.
 */
export interface LinkCarrier {
  /** Gateway serves sessions and knows this computer. */
  serves(computerId: string): boolean;
  /** Gateway serves this computer, and no device link reaches it (a cloud machine): the phone opens none to it. */
  linkless?(computerId: string): boolean;
  /** Gateway says the computer's own socket is up. */
  online(computerId: string): boolean;
  /** The computer as the session server sees it, or why Gateway refused this phone; `undefined` when it says nothing. */
  state(computerId: string): LinkState | undefined;
  subscribe(listener: () => void): () => void;
  request(computerId: string, request: object, options?: { id?: string; timeoutMs?: number }): Promise<unknown>;
  command(computerId: string, input: { id?: string; threadId: string; action: object }, onState?: (state: CommandState, reason?: string) => void): { id: string; sent: boolean; done: Promise<{ state: "completed" | "rejected"; reason?: string }> };
  watch(computerId: string, threadId: string, after: number, listener: WatchListener): () => void;
  control(computerId: string, threadId: string): ReturnType<LinkSession["control"]>;
  /** Gateway holds the session: the computer uploaded its row, so the phone can open it. */
  holds(computerId: string, threadId: string): boolean;
}

export interface ComputerLinksDeps {
  /** Gateway's session server, when this phone uses it. Without one, links work as before. */
  carrier?: LinkCarrier;
  /** The account and the computer's verified runner; `undefined` when it is not a destination for this phone. */
  peer(computerId: string): Promise<LinkPeerInfo | undefined>;
  /** Gateway's relay leg with the proof headers (`CoreClient.computerLinkConnect`). */
  relay(computerId: string, proof: Record<string, string>): LinkSocket;
  /**
   * A direct WebSocket to a computer's private address. A target with a `cert` (the `tls` path) must be dialled over
   * TLS that accepts exactly the certificate with that pin, and never as anything else.
   */
  dial(target: DirectTarget): LinkSocket;
  /**
   * The direct address that last worked, per computer, with its pin on the `tls` path (not secrets: a private network
   * address, and a hash the computer sends to any phone it links with).
   */
  remembered: { get(computerId: string): DirectTarget | undefined; set(computerId: string, target: DirectTarget): void };
  /** Gateway's clock now, for the proof's `issuedAt`. */
  gatewayNow(): number;
  verify: TransportOptions["verify"];
  /** The direct path this platform dials ({@link DirectPath}). `ws` by default. */
  direct?: DirectPath;
  /** Tests: the transport opener, and the jitter's randomness. */
  open?: typeof openLinkTransport;
  random?: () => number;
}

/** The first wait after a failure; it doubles to {@link BACKOFF_MAX_MS}. */
export const BACKOFF_FIRST_MS = 1000;
export const BACKOFF_MAX_MS = 30_000;
/** A link that stayed up this long resets the backoff. */
export const STABLE_MS = 60_000;
/** Extra jitter on top of a refusal's `Retry-After`. */
export const RETRY_AFTER_JITTER_MS = 5000;
/** A refusal that asked to wait, with no `Retry-After` the platform could read. */
const DEFAULT_RETRY_AFTER_MS = 30_000;
/** How long a direct address may take to answer while on the relay. */
export const DIRECT_TRY_MS = 2000;
/** How long the live transport has to answer a ping after a network change. */
export const PROBE_MS = 3000;
/** A link nobody uses closes after this, so moving between screens does not reopen it. */
export const LINK_LINGER_MS = 30_000;
/** How long a request waits for a listed computer's link to open before saying it can't be reached. */
export const LINK_READY_MS = 8000;

/** The wait before attempt number `failures` (0-based): 1 s × 2ⁿ up to 30 s, times a jitter in [0.5, 1.0]. */
export function backoffMs(failures: number, random: () => number = Math.random): number {
  const base = Math.min(BACKOFF_MAX_MS, BACKOFF_FIRST_MS * 2 ** Math.min(failures, 15));
  return Math.round(base * (0.5 + random() * 0.5));
}

/**
 * What one ended link (or failed attempt) says about the computer. `problem`: a reason the person must hear, and the
 * supervisor stops trying on its own; `asleep`; `retryAfterMs`: a refusal that asked to wait.
 */
export function classifyEnd(error: LinkError): { problem?: LinkProblem; asleep?: boolean; offline?: boolean; retryAfterMs?: number; stop?: boolean } {
  const reason = endReason(error);
  switch (reason) {
    case "computer_sleeping": return { asleep: true };
    case "revoked": return { problem: "revoked", stop: true };
    case "remote_control_off": return { problem: "remote_control_off", stop: true };
    case "policy": return { problem: "policy", stop: true };
    // The computer asks its person now: keep trying, so the link opens once they allow this phone.
    case "not_allowed": return { problem: "not_allowed" };
    case "signed_out": return { problem: "computer_signed_out", stop: true };
    case "shutting_down": return { offline: true };
    case "replaced": case "protocol": return {};
  }
  if (error.kind === "auth") return { problem: "auth", stop: true };
  const { code, status, retryAfterMs } = error.detail;
  if (status === 409) return { asleep: true };
  if (status === 429 || status === 503) return { retryAfterMs: retryAfterMs ?? DEFAULT_RETRY_AFTER_MS };
  if (status === 401) return { problem: "phone_signed_out", stop: true };
  if (status === 403) return { problem: "forbidden", stop: true };
  if (status === 404) return { problem: "not_found", stop: true };
  if (code !== undefined && error.kind === "closed") {
    switch (RELAY_CLOSE_CODES[code]) {
      case "host_replaced": return { problem: "taken_over" };
      case "access_ended": return { problem: "access_ended", stop: true };
      case "host_timeout": return { offline: true };
      case "gateway_restart": return {};
    }
  }
  return {};
}

type WatchEntry = { threadId: string; after: number; listener: WatchListener; detach?: () => void };
type Via = "direct" | "relay";
type Opened = { transport: LinkTransport; via: Via; target?: DirectTarget };

class Slot {
  status: LinkStatus = "idle";
  via?: Via;
  session: LinkSession;
  users = 0;
  failures = 0;
  /** When the current transport went live. */
  since = 0;
  /** Bumped to cancel an attempt in flight. */
  generation = 0;
  timer?: ReturnType<typeof setTimeout>;
  linger?: ReturnType<typeof setTimeout>;
  problem?: LinkProblem;
  asleep = false;
  /** A reason that ends trying until something new (a screen, the foreground, the network, Gateway's list). */
  stopped = false;
  /** Resuming replacements in flight ({@link ComputerLinks.replace}): the transport they replace may end with `replaced`. */
  replacing = 0;
  readonly watches = new Set<WatchEntry>();
  readonly listeners = new Set<() => void>();
  constructor(readonly computerId: string, session: LinkSession) {
    this.session = session;
  }
}

export class ComputerLinks {
  private readonly slots = new Map<string, Slot>();
  private foreground = true;
  private connected = new Set<string>();
  private readonly listeners = new Set<() => void>();
  private closed = false;

  constructor(private readonly deps: ComputerLinksDeps) {}

  private get path(): DirectPath {
    return this.deps.direct ?? "ws";
  }

  /** The remembered direct address of a computer, when this platform's path may dial it. */
  private rememberedTarget(computerId: string): DirectTarget | undefined {
    const target = this.path === "off" ? undefined : this.deps.remembered.get(computerId);
    return dialable(target, this.path) ? target : undefined;
  }

  private slot(computerId: string): Slot {
    let slot = this.slots.get(computerId);
    if (!slot) {
      slot = new Slot(computerId, undefined as never);
      slot.session = this.newSession(slot);
      this.slots.set(computerId, slot);
    }
    return slot;
  }

  private newSession(slot: Slot) {
    return new LinkSession({ onEnd: (error) => this.lost(slot, error) });
  }

  /**
   * Whether `deviceId` is the computer's runner device, or a device its runner vouches for as on the same machine
   * (checked as the link checks it at `auth`). Not one of this phone's destinations, or Gateway did not answer: no.
   */
  async runsOn(computerId: string, deviceId: string): Promise<boolean> {
    const peer = await this.deps.peer(computerId).catch(() => undefined);
    if (!peer) return false;
    if (peer.computer.runnerDeviceId === deviceId) return true;
    return !!(await peer.computer.sameMachine?.(deviceId).catch(() => undefined));
  }

  /** Keeps a link to `computerId` open (or opening) until the returned release. */
  acquire(computerId: string): () => void {
    // The session server is the only way to it: nothing to open.
    if (this.deps.carrier?.linkless?.(computerId)) return () => undefined;
    const slot = this.slot(computerId);
    slot.users++;
    clearTimeout(slot.linger);
    slot.linger = undefined;
    if (slot.status === "idle" || (slot.status === "offline" && slot.timer === undefined)) {
      slot.stopped = false;
      this.connect(slot);
    }
    let released = false;
    return () => {
      if (released) return;
      released = true;
      slot.users--;
      if (slot.users > 0) return;
      slot.linger = setTimeout(() => {
        slot.linger = undefined;
        if (slot.users === 0) this.end(slot);
      }, LINK_LINGER_MS);
    };
  }

  status(computerId: string): LinkStatus {
    return this.slots.get(computerId)?.status ?? "idle";
  }

  /**
   * The computer's link as the screens name it; `undefined` when this phone knows nothing of it beyond Gateway's lists
   * (no screen opened its link yet), so the screens go by its presence.
   */
  state(computerId: string): LinkState | undefined {
    const slot = this.slots.get(computerId);
    if (slot?.status === "live") return { kind: slot.via ?? "relay" };
    // The session server knows every computer's state; a link to it is only a faster path.
    const carried = this.deps.carrier?.state(computerId);
    if (carried) return carried;
    if (!slot || (slot.status === "idle" && !slot.problem && !slot.asleep)) return undefined;
    if (slot.problem) return { kind: "error", reason: slot.problem };
    if (slot.asleep) return { kind: "asleep" };
    if (slot.status === "connecting") return { kind: "connecting" };
    return { kind: "offline" };
  }

  /** Whether requests and commands to the computer go through Gateway's session server now, not a direct link. */
  carried(computerId: string): boolean {
    return !!this.carrierFor(computerId);
  }

  /** Whether Gateway's session server holds the session: a session started over it opens once this is true. */
  holds(computerId: string, threadId: string): boolean {
    return !!this.deps.carrier?.holds(computerId, threadId);
  }

  /** Whether a link is live now, or Gateway's session server carries the computer. */
  live(computerId: string): boolean {
    return this.status(computerId) === "live" || !!this.deps.carrier?.serves(computerId);
  }

  /**
   * Online for the phone: a live link, the session server says the computer is connected, or Gateway lists a live
   * host connection for it and this phone's last attempt to open a link did not fail. A listed computer this phone
   * cannot reach is not online here.
   */
  online(computerId: string): boolean {
    return this.status(computerId) === "live" || !!this.deps.carrier?.online(computerId) || (this.connected.has(computerId) && this.status(computerId) !== "offline");
  }

  /** Gateway lists a live host connection for the computer (`GET /v1/computers/connected`). */
  listed(computerId: string): boolean {
    return this.connected.has(computerId);
  }

  /** The computers with a live link, then the others Gateway lists: where a link may reach a session now. */
  reachable(): string[] {
    const live = [...this.slots.values()].filter((slot) => slot.status === "live").map((slot) => slot.computerId);
    return [...new Set([...live, ...this.connected])];
  }

  /**
   * Waits up to `timeoutMs` for a live link to the computer, opening one (or trying again now) if needed. `true` once
   * live; `false` when an attempt failed or the time ran out.
   */
  async ready(computerId: string, timeoutMs = LINK_READY_MS): Promise<boolean> {
    if (this.live(computerId)) return true;
    const slot = this.slot(computerId);
    const release = this.acquire(computerId);
    try {
      if (slot.status === "offline") {
        slot.stopped = false;
        this.connect(slot);
      }
      return await new Promise<boolean>((resolve) => {
        const done = (value: boolean) => {
          clearTimeout(timer);
          stop();
          resolve(value);
        };
        const timer = setTimeout(() => done(false), timeoutMs);
        const stop = this.subscribe(computerId, () => {
          const status = this.status(computerId);
          if (status === "live") done(true);
          else if (status === "offline" || status === "idle") done(false);
        });
        if (this.live(computerId)) done(true);
      });
    } finally {
      release();
    }
  }

  /** The computer's `hello`, while a link is live. */
  hello(computerId: string) {
    const slot = this.slots.get(computerId);
    return slot?.status === "live" ? slot.session.current?.hello : undefined;
  }

  /** Hears every change of one computer's status. */
  subscribe(computerId: string, listener: () => void): () => void {
    const slot = this.slot(computerId);
    slot.listeners.add(listener);
    const carried = this.deps.carrier?.subscribe(listener);
    return () => {
      slot.listeners.delete(listener);
      carried?.();
    };
  }

  /** Hears every change of any computer's status, and of the connected list. */
  subscribeAll(listener: () => void): () => void {
    this.listeners.add(listener);
    const carried = this.deps.carrier?.subscribe(listener);
    return () => {
      this.listeners.delete(listener);
      carried?.();
    };
  }

  /**
   * `GET /v1/computers/connected`'s answer. A listed computer is awake again; one that is used and waits to retry
   * tries at once.
   */
  noteConnected(computerIds: Iterable<string>) {
    this.connected = new Set(computerIds);
    for (const slot of this.slots.values()) {
      if (!this.connected.has(slot.computerId)) continue;
      slot.asleep = false;
      if (slot.users > 0 && slot.status === "offline") {
        slot.stopped = false;
        slot.failures = 0;
        this.connect(slot);
      }
    }
    this.changed();
  }

  /** The app came to the foreground (resume what is used) or went to the background (close every transport, gracefully). */
  setForeground(active: boolean) {
    if (this.foreground === active) return;
    this.foreground = active;
    for (const slot of this.slots.values()) {
      if (!active) this.suspend(slot);
      else if (slot.users > 0) this.revive(slot);
    }
  }

  /**
   * The phone's network changed: a live transport may be dead without knowing it. Ping it, and at the same time dial a
   * replacement that resumes the session; whichever answers first stays. A computer waiting to retry tries now.
   */
  networkChanged() {
    if (this.closed || !this.foreground) return;
    for (const slot of this.slots.values()) {
      if (slot.users === 0) continue;
      if (slot.status === "live") void this.check(slot);
      else this.revive(slot);
    }
  }

  /** Sign-out or another organization: every link closes for good. */
  close() {
    this.closed = true;
    for (const slot of this.slots.values()) this.end(slot);
    this.slots.clear();
  }

  /**
   * A trust change on this phone: every link session ends, and the computers in use open again, each only after it
   * is verified anew (a removed computer is not).
   */
  reset() {
    if (this.closed) return;
    for (const slot of this.slots.values()) {
      this.end(slot);
      slot.problem = undefined;
      slot.asleep = false;
      if (slot.users > 0) this.revive(slot);
    }
  }

  /** A computer request over the live link. Rejects with `LinkError` `closed` when there is none. */
  request(computerId: string, request: object, options?: { id?: string; timeoutMs?: number }): Promise<unknown> {
    const carrier = this.carrierFor(computerId);
    if (carrier) return carrier.request(computerId, request, options);
    const session = this.liveSession(computerId);
    return session ? session.request(request, options) : Promise.reject(new LinkError("closed"));
  }

  /**
   * A code command over the live link. `sent`: the command's frame went out (or waits in the session for a resume), so
   * it may run even if no result comes back; with no live link nothing was sent.
   */
  command(computerId: string, input: { id?: string; threadId: string; action: object }, onState?: (state: CommandState, reason?: string) => void) {
    const carrier = this.carrierFor(computerId);
    if (carrier) return carrier.command(computerId, input, onState);
    const session = this.liveSession(computerId);
    if (!session) return { id: input.id ?? "", sent: false, done: Promise.reject(new LinkError("closed")) as Promise<{ state: "completed" | "rejected"; reason?: string }> };
    return session.command(input, onState);
  }

  /** Follows a session on this computer for as long as it is watched, across transports. Returns the unwatch. */
  watch(computerId: string, threadId: string, after: number, listener: WatchListener): () => void {
    const slot = this.slot(computerId);
    const entry: WatchEntry = { threadId, after, listener };
    slot.watches.add(entry);
    this.attachWatch(slot.session, entry);
    // Watchers of this thread that a watch error left behind (one with no error handling of its own, such as the
    // control state's) ride along on the new watch.
    for (const other of slot.watches) if (other !== entry && other.threadId === threadId && !other.detach) this.attachWatch(slot.session, other);
    // The session server follows it too. Its refusal (a session it does not hold) does not end the link's watch.
    const { error: _linkOnly, ...carriedListener } = listener;
    const carried = this.deps.carrier?.watch(computerId, threadId, after, carriedListener);
    return () => {
      slot.watches.delete(entry);
      entry.detach?.();
      entry.detach = undefined;
      carried?.();
    };
  }

  /** The last control state of a watched session, from the live link or the session server. */
  control(computerId: string, threadId: string) {
    return this.liveSession(computerId)?.control(threadId) ?? (this.deps.carrier?.serves(computerId) ? this.deps.carrier.control(computerId, threadId) : undefined);
  }

  /**
   * The session server, for a request or a command to `computerId`: when it serves the computer and no direct link is
   * up. A direct link on a private network is the faster path; the relay is not, so the server wins over it.
   */
  private carrierFor(computerId: string): LinkCarrier | undefined {
    const carrier = this.deps.carrier;
    if (!carrier?.serves(computerId)) return undefined;
    const slot = this.slots.get(computerId);
    return slot?.status === "live" && slot.via === "direct" && slot.session.open ? undefined : carrier;
  }

  private liveSession(computerId: string): LinkSession | undefined {
    const slot = this.slots.get(computerId);
    return slot?.status === "live" && slot.session.open ? slot.session : undefined;
  }

  private attachWatch(session: LinkSession, entry: WatchEntry) {
    entry.detach?.();
    entry.detach = session.watch(entry.threadId, entry.after, {
      ...entry.listener,
      events: (events) => {
        for (const event of events) if (event.seq > entry.after) entry.after = event.seq;
        entry.listener.events?.(events);
      },
      error: (code, message) => {
        // The computer ended the watch: it is no longer in the session.
        entry.detach = undefined;
        entry.listener.error?.(code, message);
      },
    });
  }

  private changed(slot?: Slot) {
    if (slot) for (const listener of slot.listeners) listener();
    for (const listener of this.listeners) listener();
  }

  private setStatus(slot: Slot, status: LinkStatus) {
    if (slot.status === status) return;
    slot.status = status;
    this.changed(slot);
  }

  /** Background: the transport closes gracefully, and the session waits to be resumed. */
  private suspend(slot: Slot) {
    slot.generation++;
    clearTimeout(slot.timer);
    slot.timer = undefined;
    slot.via = undefined;
    slot.session.suspend();
    this.setStatus(slot, "idle");
  }

  /** Nobody uses it any more, or the account ends: the session ends for good, and a new one waits for the next use. */
  private end(slot: Slot) {
    slot.generation++;
    clearTimeout(slot.timer);
    slot.timer = undefined;
    slot.via = undefined;
    const old = slot.session;
    slot.session = this.newSession(slot);
    for (const entry of slot.watches) this.attachWatch(slot.session, entry);
    old.close();
    this.setStatus(slot, "idle");
  }

  /** Something new happened (foreground, network, a screen): a computer not live tries now, with backoff from scratch. */
  private revive(slot: Slot) {
    if (slot.status === "live" || slot.status === "connecting" && slot.timer === undefined) return;
    slot.stopped = false;
    slot.failures = 0;
    this.connect(slot);
  }

  private retry(slot: Slot, retryAfterMs?: number) {
    if (this.closed || !this.foreground || slot.users === 0) return this.setStatus(slot, slot.users === 0 ? "idle" : "offline");
    if (slot.stopped) return;
    const random = this.deps.random ?? Math.random;
    const delay = retryAfterMs !== undefined ? retryAfterMs + Math.round(random() * RETRY_AFTER_JITTER_MS) : backoffMs(slot.failures, random);
    slot.failures++;
    clearTimeout(slot.timer);
    slot.timer = setTimeout(() => {
      slot.timer = undefined;
      this.connect(slot);
    }, delay);
  }

  /** Records what an end or a failed attempt says about the computer; returns a refusal's wait. */
  private learn(slot: Slot, error: LinkError) {
    const verdict = classifyEnd(error);
    if (verdict.problem) slot.problem = verdict.problem;
    if (verdict.asleep) slot.asleep = true;
    if (verdict.stop) slot.stopped = true;
    this.changed(slot);
    return verdict.retryAfterMs;
  }

  private connect(slot: Slot) {
    if (this.closed || !this.foreground) return;
    clearTimeout(slot.timer);
    slot.timer = undefined;
    const generation = ++slot.generation;
    this.setStatus(slot, "connecting");
    void this.attempt(slot, generation).then((result) => {
      if (generation !== slot.generation) {
        if ("transport" in result) result.transport.close();
        return;
      }
      if ("notDestination" in result) {
        // Not a computer this phone can link to (not verified, or not one of its devices): no point trying again
        // until something changes (a screen opens it anew, the foreground, Gateway's list, a trust change).
        slot.stopped = true;
        this.setStatus(slot, "offline");
        return;
      }
      if (!("transport" in result)) {
        const wait = result.error ? this.learn(slot, result.error) : undefined;
        this.setStatus(slot, "offline");
        this.retry(slot, wait);
        return;
      }
      this.adopt(slot, result);
    });
  }

  /**
   * Dials the remembered direct address (when this platform's path may dial it: {@link dialable}) and the relay at
   * once, each asking to resume; the first handshake wins.
   */
  private async attempt(slot: Slot, generation: number): Promise<Opened | { error?: LinkError } | { notDestination: true }> {
    let peer: LinkPeerInfo | undefined;
    try {
      peer = await this.deps.peer(slot.computerId);
    } catch {
      // Gateway did not answer: try again later.
      return {};
    }
    if (!peer) return { notDestination: true };
    if (generation !== slot.generation) return {};
    const dial = this.dialer(slot, peer);
    const target = this.rememberedTarget(slot.computerId);
    const tries: Promise<Opened>[] = [];
    if (target) tries.push(dial.direct(target));
    tries.push(dial.relay());
    const won = await first(tries);
    // The relay's refusal says the most about the computer; a direct address that did not answer says little.
    return won.value ?? { error: won.errors.find((error) => error.detail.status !== undefined || error.kind === "auth") ?? won.errors.at(-1) };
  }

  /** Opens transports for one computer, each asking to resume the slot's session. */
  private dialer(slot: Slot, peer: LinkPeerInfo) {
    const open = this.deps.open ?? openLinkTransport;
    const ticket = slot.session.ticket();
    const transport = (socket: () => LinkSocket, handshakeMs?: number) => Promise.resolve().then(() => open({
      socket: socket(),
      scope: peer.scope,
      phone: { deviceId: peer.deviceId, sign: peer.sign },
      computer: peer.computer,
      verify: this.deps.verify,
      ...(ticket ? { resume: ticket } : {}),
      ...(handshakeMs ? { handshakeMs } : {}),
    }));
    return {
      direct: (target: DirectTarget, handshakeMs?: number) => transport(() => this.deps.dial(target), handshakeMs).then((opened): Opened => ({ transport: opened, via: "direct", target })),
      relay: async (): Promise<Opened> => {
        const proof = await linkConnectHeaders({ gatewayOrigin: peer.scope.gatewayOrigin, computerId: slot.computerId, deviceId: peer.deviceId, now: this.deps.gatewayNow(), sign: peer.signText });
        return { transport: await transport(() => this.deps.relay(slot.computerId, proof)), via: "relay" };
      },
    };
  }

  private adopt(slot: Slot, opened: Opened) {
    slot.via = opened.via;
    slot.since = Date.now();
    slot.problem = undefined;
    slot.asleep = false;
    slot.stopped = false;
    if (opened.via === "direct" && opened.target) this.deps.remembered.set(slot.computerId, opened.target);
    slot.session.attach(opened.transport);
    this.setStatus(slot, "live");
    this.changed(slot);
    if (opened.via === "relay" && directTargets(opened.transport.hello, this.path).length) void this.upgrade(slot, opened.transport);
  }

  /**
   * On the relay: the first direct address that answers within {@link DIRECT_TRY_MS} takes over, resuming the session.
   * The addresses are the ones this platform's path dials ({@link directTargets}), at most 4.
   */
  private async upgrade(slot: Slot, relayed: LinkTransport) {
    const generation = slot.generation;
    let peer: LinkPeerInfo | undefined;
    try {
      peer = await this.deps.peer(slot.computerId);
    } catch {
      return;
    }
    if (!peer || generation !== slot.generation || slot.session.current !== relayed) return;
    const dial = this.dialer(slot, peer);
    await this.replace(slot, relayed, directTargets(relayed.hello, this.path).slice(0, 4).map((target) => dial.direct(target, DIRECT_TRY_MS)));
  }

  /**
   * After a network change: a resuming replacement (the remembered direct address this path may dial, and the relay)
   * is dialled while the live transport is pinged. A replacement that
   * opens takes over ({@link replace}); with none, the live transport stays if it answered within 3 s and closes if not.
   */
  private async check(slot: Slot) {
    const current = slot.session.current;
    if (!current) return;
    const generation = slot.generation;
    let peer: LinkPeerInfo | undefined;
    try {
      peer = await this.deps.peer(slot.computerId);
    } catch {
      return;
    }
    if (!peer || generation !== slot.generation || slot.session.current !== current) return;
    const dial = this.dialer(slot, peer);
    const target = this.rememberedTarget(slot.computerId);
    const probe = current.probe(PROBE_MS);
    if (await this.replace(slot, current, [...(target ? [dial.direct(target)] : []), dial.relay()])) return;
    // Neither answered: the transport is gone; its end reopens it.
    if (!(await probe) && slot.session.current === current) current.close();
  }

  /**
   * Dials transports that resume the session `previous` carries, and moves the slot to the first that opens. Returns
   * whether one took over.
   *
   * A replacement that opens holds the session: the computer moves a resumed session to its newest link and closes the
   * one before with `replaced`, possibly before the replacement's `hello` reaches the phone. So it is adopted even when
   * `previous` still answers; closing it would leave the phone on a link the computer has let go. `lost` lets that
   * `replaced` pass while a replacement is in flight, and this reopens the link if none took over.
   */
  private async replace(slot: Slot, previous: LinkTransport, tries: Promise<Opened>[]): Promise<boolean> {
    const generation = slot.generation;
    slot.replacing++;
    let won: Opened | undefined;
    try {
      won = (await first(tries)).value;
    } finally {
      slot.replacing--;
    }
    const current = slot.session.current;
    if (won && generation === slot.generation && (current === previous || current === undefined)) {
      this.adopt(slot, won);
      return true;
    }
    won?.transport.close();
    if (generation === slot.generation && slot.status === "live" && !current) this.lost(slot, new LinkError("closed"));
    return false;
  }

  /** The session's transport ended. A resumable session waits for a new transport; one that was ended on purpose stays down. */
  private lost(slot: Slot, error: LinkError) {
    if (slot.status !== "live") return;
    // This phone's own resuming replacement took the session over: `replace` adopts it, or reopens the link.
    if (slot.replacing > 0 && endReason(error) === "replaced") return;
    slot.via = undefined;
    const wait = this.learn(slot, error);
    if (this.closed || !this.foreground || slot.users === 0) return this.setStatus(slot, "idle");
    if (slot.stopped) return this.setStatus(slot, "offline");
    // A link that lasted opens again at once; one that keeps dropping waits longer each time.
    if (Date.now() - slot.since >= STABLE_MS && wait === undefined) {
      slot.failures = 0;
      this.connect(slot);
      return;
    }
    this.setStatus(slot, "connecting");
    this.retry(slot, wait);
  }
}

/** The first promise to fulfil, with the others' errors. Later ones that fulfil are closed. */
async function first<T extends { transport: LinkTransport }>(tries: Promise<T>[]): Promise<{ value?: T; errors: LinkError[] }> {
  const errors: LinkError[] = [];
  if (!tries.length) return { errors };
  return new Promise((resolve) => {
    let pending = tries.length;
    let won = false;
    for (const attempt of tries) {
      attempt.then(
        (value) => {
          if (won) value.transport.close();
          else {
            won = true;
            resolve({ value, errors });
          }
        },
        (error: unknown) => {
          errors.push(error instanceof LinkError ? error : new LinkError("refused"));
          if (--pending === 0 && !won) resolve({ errors });
        },
      );
    }
  });
}
