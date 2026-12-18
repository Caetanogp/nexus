/**
 * The phone's side of the session server's end-to-end test (`crates/nexus-workbench/src/session_sync/gateway_e2e/
 * session_server.rs`). That Rust test runs a real Gateway and the desktop's real serve code; it starts this file and
 * steers it over a small HTTP server on 127.0.0.1. Here the app's own wiring runs: `computerLinks` and
 * `sessionServer` (the code behind `useSessionServer`), `ComputerSession` for requests, the consent store, and the
 * kit's core client, over Node's WebSocket. Only the platform is replaced: storage, the app state, the network
 * listener and the socket constructor.
 *
 * It runs only when `NEXUS_SESSION_SERVER_E2E_PHONE` names a folder: the port goes to `phone.port` there.
 */
import { createServer } from "node:http";
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { describe, it, vi } from "vitest";

const folder = process.env.NEXUS_SESSION_SERVER_E2E_PHONE;

vi.mock("react-native", () => ({
  AppState: { currentState: "active", addEventListener: () => ({ remove: () => undefined }) },
  Platform: { OS: "ios" },
}));
vi.mock("expo-router", () => ({ useFocusEffect: () => undefined, router: { push: () => undefined } }));
vi.mock("expo-network",() => ({ addNetworkStateListener: () => ({ remove: () => undefined }) }));
vi.mock("expo-crypto", () => ({ getRandomBytes: (n: number) => crypto.getRandomValues(new Uint8Array(n)) }));
vi.mock("expo-secure-store", () => {
  const kept = new Map<string, string>();
  return {
    AFTER_FIRST_UNLOCK_THIS_DEVICE_ONLY: 0,
    getItemAsync: async (key: string) => kept.get(key) ?? null,
    setItemAsync: async (key: string, value: string) => { kept.set(key, value); },
    deleteItemAsync: async (key: string) => { kept.delete(key); },
  };
});
vi.mock("./store", () => {
  const kept = new Map<string, unknown>();
  return { load: (key: string) => kept.get(key), save: (key: string, value: unknown) => { kept.set(key, value); }, remove: (key: string) => { kept.delete(key); } };
});
vi.mock("./auth", () => ({ useAuth: () => ({}), useCore: () => undefined }));
// Node's WebSocket takes headers in its options; React Native's take them as the third argument.
vi.mock("./link-socket", () => ({
  openServerSocket: (url: string, headers: Record<string, string>) => new (WebSocket as unknown as new (url: string, init: { headers: Record<string, string> }) => WebSocket)(url, { headers }),
  openLinkSocket: () => { throw new Error("no device link in this test"); },
  openPinnedLinkSocket: undefined,
}));

type Json = Record<string, unknown>;
type Fetched = { method: string; path: string; status: number; at: number };

const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

/** The longest wait an op may ask for: the Rust test's waits are all shorter. */
const MAX_WAIT_MS = 5 * 60_000;

/** Waits until `check` gives a value, or `ms` pass (at most {@link MAX_WAIT_MS}): then `undefined`. */
async function until<T>(ms: number, check: () => T | undefined | false): Promise<T | undefined> {
  const end = Date.now() + Math.min(Number.isFinite(ms) && ms > 0 ? ms : 0, MAX_WAIT_MS);
  for (;;) {
    const value = check();
    if (value) return value;
    if (Date.now() >= end) return undefined;
    await sleep(50);
  }
}

async function driver() {
  const { createCoreClient } = await import("@nexus/kit");
  const { computerLinks } = await import("./use-computer-links");
  const { sessionServer } = await import("./use-session-server");
  const { phoneIdentity } = await import("./server-identity");
  const { consentHeaders, withdrawConsent } = await import("./server-consent");
  const { remoteControlConsent } = await import("./remote-control-consent-store");
  const { consentAccount, turnOff } = await import("./remote-control-consent");
  const { computerSession } = await import("./computer-session");

  const fetched: Fetched[] = [];
  let core: ReturnType<typeof createCoreClient> | undefined;
  /** A client like `core`: `computerSession` keeps one screen per client and computer, so a second screen needs one. */
  let another: (() => ReturnType<typeof createCoreClient>) | undefined;
  let gateway = "";
  let identity: Awaited<ReturnType<typeof phoneIdentity>> | undefined;
  const watched = new Map<string, Json[]>();
  const watchErrors = new Map<string, string[]>();
  const sessions = new Map<string, Awaited<ReturnType<typeof computerSession>>>();

  const need = () => {
    if (!core) throw new Error("init first");
    return core;
  };
  const server = () => sessionServer(need(), gateway);
  const links = () => computerLinks(need(), gateway);
  const journal = () => {
    let saved: unknown;
    return { load: async () => saved as never, save: async (value: unknown) => { saved = value; }, remove: async () => { saved = undefined; } };
  };
  /** What the new-session screen asked the computer and what came back, for a finding's detail. */
  const requests: Json[] = [];
  const traced = <L extends { request: (computerId: string, request: object, options?: object) => Promise<unknown>; carried?: (computerId: string) => boolean }>(inner: L): L =>
    new Proxy(inner, {
      get(target, name, receiver) {
        if (name !== "request") {
          const value = Reflect.get(target, name, receiver) as unknown;
          return typeof value === "function" ? value.bind(target) : value;
        }
        return async (computerId: string, request: object, options?: object) => {
          const entry: Json = { kind: (request as Json).kind ?? null, carried: target.carried?.(computerId) ?? null };
          requests.push(entry);
          try {
            entry.reply = (await target.request(computerId, request, options)) as Json;
            return entry.reply;
          } catch (error) {
            entry.error = error instanceof Error ? `${error.name}: ${error.message}` : String(error);
            throw error;
          }
        };
      },
    });
  /** Each traced request with the reply's top-level fields, which is enough to see why the screen rejected it. */
  const traces = () =>
    requests.map(({ reply, ...entry }) => ({
      ...entry,
      reply: reply && typeof reply === "object" ? Object.fromEntries(Object.entries(reply).map(([key, value]) => [key, typeof value === "object" ? (Array.isArray(value) ? `[${value.length}]` : "{…}") : value])) : (reply ?? null),
    }));
  /** The new-session screen for `computerId`; `screen` names another one, opened anew. */
  const session = async (computerId: string, screen?: string) => {
    const key = screen ? `${computerId}:${screen}` : computerId;
    let held = sessions.get(key);
    if (!held) {
      const me = await need().me();
      const id = identity ?? (await phoneIdentity(need()));
      held = await computerSession({
        core: screen && another ? another() : need(),
        scope: { gateway: gateway.replace(/\/+$/, ""), tenantId: me.tenant.id, personId: me.user!.id },
        computerId,
        sender: { deviceId: id.deviceId, holder: id.holder },
        journal: journal(),
        links: traced(links()),
      });
      sessions.set(key, held);
      held.setActive(true);
    }
    return held;
  };
  const view = (state: ReturnType<Awaited<ReturnType<typeof computerSession>>["snapshot"]>) => ({
    projects: state.projects.map((project) => ({ id: project.id, name: project.name })),
    created: state.created ?? null,
    error: state.error ?? null,
    notice: state.notice ?? null,
    pending: state.pending?.kind ?? null,
    loaded: state.loaded,
    problem: state.problem ?? null,
    computers: state.computers.map((each) => ({ id: each.computerId, enabled: each.enabled, expiresAt: each.expiresAt, capabilities: each.capabilities })),
  });
  /** The link's view of a computer, which decides whether the screen describes it at all. */
  const linkState = (computerId: string) => {
    const link = links();
    return { carried: link.carried?.(computerId) ?? null, live: link.live(computerId), online: link.online(computerId), status: link.status(computerId), listed: link.listed(computerId), now: Date.now() };
  };

  const ops: Record<string, (input: Json) => Promise<unknown>> = {
    async init(input) {
      gateway = String(input.gateway);
      const recording = async (request: Request | string | URL, init?: RequestInit) => {
        const url = new URL(typeof request === "string" || request instanceof URL ? request : request.url);
        const method = (init?.method ?? (request instanceof Request ? request.method : "GET")).toUpperCase();
        const answer = await fetch(request, init);
        fetched.push({ method, path: url.pathname, status: answer.status, at: Date.now() });
        return answer;
      };
      another = () => createCoreClient({ baseUrl: gateway, apiKey: String(input.apiKey), fetch: recording, client: "nexus-mobile-e2e" });
      core = another();
      // Sign-in names the account Remote control's consent is kept by, as `auth.tsx` does.
      const me = await core.me();
      remoteControlConsent.setAccount(consentAccount({ gateway, tenant: me.tenant.id, user: me.user?.id }));
      return {};
    },
    /** The phone's device, registered as the app registers it. */
    async register() {
      identity = await phoneIdentity(need());
      return { deviceId: identity.deviceId };
    },
    /** What Gateway records for this phone (`GET /v1/computers/consent`). */
    async consent() {
      const id = identity ?? (await phoneIdentity(need()));
      return (await need().readServerConsent(await consentHeaders(need(), gateway, id))) ?? null;
    },
    /** The person taps Enable, and the app opens its links as on launch. Nothing calls `start()` by hand. */
    async enable(input) {
      await remoteControlConsent.load();
      const granted = await remoteControlConsent.grant(new Date().toISOString(), Date.now());
      links();
      const started = Date.now();
      const live = await until(Number(input.timeoutMs ?? 10_000), () => server().connection.state.kind === "live");
      return { granted, live: !!live, state: server().connection.state, ms: Date.now() - started };
    },
    /** The app goes to the background and comes back. */
    async foreground() {
      server().connection.setForeground(false);
      server().connection.setForeground(true);
      return {};
    },
    async state() {
      const connection = server().connection;
      return { state: connection.state, serves: connection.serves, computers: connection.computers(), threads: connection.threads() };
    },
    /** Waits for the state to be `kind` (and `reason`, when given). */
    async waitState(input) {
      const ok = await until(Number(input.timeoutMs ?? 10_000), () => {
        const state = server().connection.state as { kind: string; reason?: string };
        return state.kind === input.kind && (input.reason === undefined || state.reason === input.reason);
      });
      return { ok: !!ok, state: server().connection.state };
    },
    /** The app's session list from the server: waits until it names `sessionId` (or no longer does, `gone`). */
    async listed(input) {
      const want = String(input.sessionId);
      const gone = input.gone === true;
      const found = await until(Number(input.timeoutMs ?? 10_000), () => {
        const named = server().connection.threads().some((thread) => thread.sessionId === want);
        return named !== gone;
      });
      return { ok: !!found, threads: server().connection.threads() };
    },
    async fetches() {
      return fetched;
    },
    /** Waits until the session server carries `computerId` on a live link. */
    async carried(input) {
      const computerId = String(input.computerId);
      const ok = await until(Number(input.timeoutMs ?? 10_000), () => linkState(computerId).carried && linkState(computerId).live);
      return { ok: !!ok, link: linkState(computerId) };
    },
    /** A new-session screen for `computerId`: it describes the computer's projects by itself once active. */
    async describe(input) {
      const held = await session(String(input.computerId), input.screen === undefined ? undefined : String(input.screen));
      await until(Number(input.timeoutMs ?? 15_000), () => held.snapshot().projects.length > 0 || !!held.snapshot().error);
      return { ...view(held.snapshot()), requests: traces(), link: linkState(String(input.computerId)), presenceReads: fetched.filter((entry) => entry.path === "/v1/computers").map((entry) => entry.at) };
    },
    /** Starts a session from the new-session screen; waits until its history opens, or `timeoutMs`. */
    async start(input) {
      const held = await session(String(input.computerId));
      const since = Date.now();
      held.selectProject(String(input.projectId));
      held.setDraft(String(input.text));
      await held.start();
      const timeout = Number(input.timeoutMs ?? 20_000);
      // The session screen opens on the new id at once, before the computer's first upload: watched as `created`.
      if (await until(timeout, () => !!held.snapshot().created || !!held.snapshot().error)) {
        const created = held.snapshot().created;
        if (created) await ops.watch({ computerId: input.computerId, sessionId: created.threadId, as: "created" });
      }
      await until(timeout, () => held.snapshot().created?.ready || held.snapshot().created?.stalled || !!held.snapshot().error);
      const sealedReads = fetched.filter((entry) => entry.at >= since && entry.method === "GET" && entry.path.startsWith("/v1/threads/"));
      return { ...view(held.snapshot()), sealedReads, ms: Date.now() - since, requests: traces() };
    },
    /** Follows a session's events over the socket, as the session screen does; `as` names a second watch of it. */
    async watch(input) {
      const key = String(input.as ?? input.sessionId);
      if (!watched.has(key)) {
        const events: Json[] = [];
        watched.set(key, events);
        server().connection.watch(String(input.computerId), String(input.sessionId), -1, {
          events: (page) => { events.push(...(page as Json[])); },
          error: (code) => { watchErrors.set(key, [...(watchErrors.get(key) ?? []), code]); },
        });
      }
      return {};
    },
    /** The watched events, once one matches `field` = `value` (any event without them), and the watch's errors. */
    async events(input) {
      const key = String(input.as ?? input.sessionId);
      const events = watched.get(key) ?? [];
      const field = input.field as string | undefined;
      await until(Number(input.timeoutMs ?? 10_000), () => events.some((event) => !field || JSON.stringify(event[field]) === JSON.stringify(input.value)));
      return { events, errors: watchErrors.get(key) ?? [] };
    },
    /** A command through the links, as the composer and the approval card send it. */
    async command(input) {
      const started = Date.now();
      const sent = links().command(String(input.computerId), { threadId: String(input.sessionId), action: input.action as object });
      const outcome = await Promise.race([
        sent.done.then((done) => ({ done }), (error: unknown) => ({ error: String(error) })),
        sleep(Number(input.timeoutMs ?? 20_000)).then(() => ({ timeout: true })),
      ]);
      return { id: sent.id, sent: sent.sent, ...outcome, ms: Date.now() - started };
    },
    /** A bare computer request through the links, with its own `timeoutMs`. */
    async request(input) {
      const started = Date.now();
      try {
        const reply = await links().request(String(input.computerId), input.request as object, { timeoutMs: Number(input.timeoutMs ?? 30_000) });
        return { reply, ms: Date.now() - started };
      } catch (error) {
        return { error: String(error), code: (error as { code?: string }).code ?? null, ms: Date.now() - started };
      }
    },
    /** Off in Settings: the consent kept here goes, then Gateway's record. */
    async withdraw() {
      await turnOff(remoteControlConsent, () => withdrawConsent(need(), gateway));
      return {};
    },
  };

  let finish!: () => void;
  const finished = new Promise<void>((resolve) => { finish = resolve; });
  const http = createServer((request, response) => {
    let body = "";
    request.on("data", (chunk) => { body += chunk; });
    request.on("end", () => {
      void (async () => {
        try {
          const input = (body ? JSON.parse(body) : {}) as Json;
          const op = String(input.op);
          if (op === "done") {
            response.end("{}");
            finish();
            return;
          }
          const run = Object.hasOwn(ops, op) ? ops[op] : undefined;
          if (!run) throw new Error("unknown op");
          response.setHeader("content-type", "application/json");
          response.end(JSON.stringify((await run(input)) ?? {}));
        } catch (error) {
          // The stack goes to the test's own output; the caller gets the message only.
          console.error("phone op failed", error);
          response.statusCode = 500;
          response.setHeader("content-type", "application/json");
          response.end(JSON.stringify({ error: error instanceof Error ? error.message : "op failed" }));
        }
      })();
    });
  });
  await new Promise<void>((resolve) => http.listen(0, "127.0.0.1", resolve));
  const address = http.address();
  if (!address || typeof address === "string") throw new Error("no port");
  writeFileSync(join(folder!, "phone.port"), String(address.port));
  await finished;
  http.close();
  if (core) server().connection.close();
}

describe.skipIf(!folder)("the phone against a real session server", () => {
  it("follows the Rust test's steps", { timeout: 30 * 60_000 }, driver);
});
