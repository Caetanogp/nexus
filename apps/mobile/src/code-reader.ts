/**
 * Reading synced coding sessions on the phone, the hooks: this phone as a reader, the list's titles, and
 * one session followed live. A port of Nexus UI's `synced/use-synced.ts` and `reader.ts`, with the phone's own key
 * (`device-key.ts`) and its pairing. Everything decrypted stays in memory: React state and a cache of titles that a
 * restart empties. Nothing decrypted is written to the device or sent anywhere.
 */
import { CoreError, type CoreClient, type createCoreClient, type E2eDevice, type SyncedThread } from "@nexus/kit";
import { type DeviceTrustMode, unconfirmedApprover } from "@nexus/kit/device-trust";
import { b64u, type DeviceKey } from "@nexus/kit/e2e";
import { deviceStatus, thisDevice } from "@nexus/kit/pairing";
import { followThread } from "@nexus/kit/synced-follow";
import { gatewayKeyCopies, openSyncedEvent, type OpenedEvent, readLinkEvent, SyncedKeyError, type SyncedReader, ThreadKeys } from "@nexus/kit/synced-sessions";
import { useFocusEffect } from "expo-router";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useComputerLink, useComputerLinks, useLinksVersion } from "./use-computer-links";
import { AppState, Platform } from "react-native";
import { commandFeed } from "./command-feed";
import { findLinkComputer } from "./link-owner";
import { latestTitle, mergeEvents, readerState, waitsOnYou, type ReaderState, type TitleState } from "./code-sessions";
import { createDeviceKey, forgetDeviceKey, loadDeviceKey } from "./device-key";
import { ensureGatewayDevice, needsGatewayRegistration, type PhoneDevice } from "./gateway-device";
import { connectionSignal } from "./reconnect";
import { cachedDevicesClient, forgetDevices, keepDevices } from "./remote-cache";
import { phoneTrustMode } from "./trust-pin";

type Core = ReturnType<typeof createCoreClient>;

/** How often a pending phone asks whether it was approved. */
const PENDING_POLL_MS = 3000;
/** Events per read: a session opens on its last 100 and pages back 100 at a time. */
export const EVENTS_PAGE = 100;
/** How often a list or session with a locked thread asks again for its key copy. */
export const LOCKED_POLL_MS = 15_000;
/** Timed reads in a row with no new copy before the timer slows to {@link LOCKED_SLOW_POLL_MS}: 10 minutes. */
const LOCKED_POLL_ROUNDS = 40;
/** How often a list asks for its locked threads' key copies after the fast rounds. */
export const LOCKED_SLOW_POLL_MS = 60_000;
/** A watch the computer does not know yet (`unknown_thread`) is asked for again this often, this many times. */
export const WATCH_RETRY_MS = 5000;
export const WATCH_RETRIES = 3;
/** Titles opened at once on the list. */
const TITLE_WORKERS = 6;

/** What the directory calls this phone until the person renames it. */
export const DEVICE_NAME = Platform.OS === "android" ? "Android phone" : Platform.OS === "ios" && Platform.isPad ? "iPad" : "iPhone";

const PHONE_KEYS = { load: loadDeviceKey, create: createDeviceKey, forget: forgetDeviceKey };

/**
 * This phone's device, registered when Gateway vouches for the person's devices (`gateway-device.ts`). The devices
 * list comes through `remote-cache.ts`: read again on a trust change or after 10 minutes, not on every call.
 */
export function ensurePhoneDevice(core: Pick<CoreClient, "e2eDevices" | "registerE2eDevice">): Promise<PhoneDevice> {
  return ensureGatewayDevice(cachedDevicesClient(core), PHONE_KEYS, DEVICE_NAME, () => connectionSignal());
}

/**
 * Registers this phone right after sign-in, and after an organization switch, when the list's `trust` is `gateway`
 * . Nothing shows: a failure waits for a screen that needs the device, which tries again.
 */
export function useGatewayDevice(core: Pick<CoreClient, "e2eDevices" | "registerE2eDevice"> | null | undefined): void {
  useEffect(() => {
    if (core) ensurePhoneDevice(core).catch(() => undefined);
  }, [core]);
}

export interface Reader {
  state: ReaderState | { kind: "error"; message: string };
  /** The devices list's mode: `gateway` hides pairing, codes and approvals. `undefined` until read. */
  trust?: DeviceTrustMode;
  /** Makes a key if the phone has none and registers it: the phone then waits for approval (or is trusted at once). */
  pair(): Promise<void>;
  /** A fresh key and a fresh registration, for an expired or revoked phone. */
  pairAgain(): Promise<void>;
  refresh(): void;
  busy: boolean;
}

/** This phone as a reader. The directory is read on focus, and every 3 s while the phone waits for approval. */
export function useReader(core: Core): Reader {
  const [key, setKey] = useState<DeviceKey | undefined | null>(null);
  const [directory, setDirectory] = useState<{ core: Core; devices: E2eDevice[]; trust: DeviceTrustMode }>();
  const devices = directory?.core === core ? directory.devices : undefined;
  const trust = directory?.core === core ? directory.trust : undefined;
  const [foreground, setForeground] = useState(false);
  const [failure, setFailure] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [now, setNow] = useState(Date.now);
  const [attempt, setAttempt] = useState(0);
  const reading = useRef<Core | undefined>(undefined);
  const current = useRef(core);
  current.current = core;

  const read = useCallback(() => {
    if (reading.current === core) return Promise.resolve();
    reading.current = core;
    setNow(Date.now());
    return core.e2eDevices(connectionSignal()).then(
      (list) => {
        // The newest list: remote control reads it from here until the next trust change.
        keepDevices(core, list);
        if (current.current !== core) return;
        setDirectory({ core, devices: list.devices, trust: phoneTrustMode(list) });
        setFailure(undefined);
      },
      (error: unknown) => { if (current.current === core) setFailure(message(error)); },
    ).finally(() => { if (reading.current === core) reading.current = undefined; });
  }, [core]);

  useEffect(() => {
    let live = true;
    loadDeviceKey().then(
      (loaded) => live && setKey(loaded),
      (error: unknown) => live && setFailure(message(error)),
    );
    return () => {
      live = false;
    };
  }, []);
  useFocusEffect(
    useCallback(() => {
      const update = () => {
        const active = AppState.currentState === "active";
        setForeground(active);
        if (active) void read();
      };
      update();
      const listener = AppState.addEventListener("change", update);
      return () => { listener.remove(); setForeground(false); };
    }, [read]),
  );

  const self = key && devices ? thisDevice(devices, key) : undefined;
  const pending = !!self && deviceStatus(self, Date.now(), trust) === "pending";
  useEffect(() => {
    if ((!pending && !failure) || !foreground) return;
    const timer = setInterval(() => void read(), PENDING_POLL_MS);
    return () => clearInterval(timer);
  }, [pending, failure, foreground, read]);

  // Gateway vouches: a phone with no trusted row registers now, with no screen. Only Retry asks again:
  // a read does not clear a failed registration, so a refused one is not sent every few seconds.
  const register = key !== null && !!trust && needsGatewayRegistration(trust, self);
  const [refused, setRefused] = useState<string>();
  useEffect(() => {
    if (!register) return;
    let live = true;
    ensurePhoneDevice(core).then(
      (device) => {
        if (!live || current.current !== core) return;
        setKey(device.holder);
        setDirectory({ core, devices: device.list.devices, trust: device.trust });
        setRefused(undefined);
      },
      (error: unknown) => live && setRefused(message(error)),
    );
    return () => {
      live = false;
    };
  }, [core, register, attempt]);

  const pair = useCallback(
    async (fresh: boolean) => {
      setBusy(true);
      try {
        const made = fresh ? (await forgetDeviceKey(), await createDeviceKey()) : (key ?? (await createDeviceKey()));
        setKey(made);
        await core.registerE2eDevice({ name: DEVICE_NAME, encryptionKey: b64u(made.encryptionKey), signingKey: b64u(made.signingKey) });
        forgetDevices(core);
        await read();
      } catch (error) {
        setFailure(message(error));
      } finally {
        setBusy(false);
      }
    },
    [core, key, read],
  );

  // One object while the key and the directory stay: the screens' effects key on it.
  const state = useMemo(() => readerState(key, devices, now, trust), [key, devices, now, trust]);
  const stopped = failure ?? (register ? refused : undefined);
  return {
    state: stopped && state.kind === "loading" ? { kind: "error", message: stopped } : state,
    trust,
    pair: () => pair(false),
    pairAgain: () => pair(true),
    refresh: () => {
      setRefused(undefined);
      setAttempt((n) => n + 1);
      void read();
    },
    busy,
  };
}

function message(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

type Ready = Extract<ReaderState, { kind: "ready" }>;

function threadKeys(core: Core, ready: Ready, threadId: string): ThreadKeys {
  return new ThreadKeys(threadId, ready.reader, ready.devices, gatewayKeyCopies(core, threadId, ready.reader.deviceId));
}

/**
 * The threads this phone holds a key copy for, every page of `GET /v1/devices/{id}/keys`. Read again when the list
 * shows a thread no read covered, so a session synced since does not read as locked. A computer gives this phone its
 * copies later (after approval, or as it syncs), so while a listed thread is still locked it reads again on focus, back
 * in the foreground, and every {@link LOCKED_POLL_MS}, slowing to {@link LOCKED_SLOW_POLL_MS} after
 * {@link LOCKED_POLL_ROUNDS} reads found nothing new; one read at a time, none in the background or off screen, and
 * none while every thread opens.
 */
export function useHeldThreads(core: Core, reader: SyncedReader | undefined, threads: readonly SyncedThread[]): Set<string> | undefined {
  const [state, setState] = useState<{ core: Core; deviceId: string; held: Set<string>; asked: Set<string> }>();
  const [round, setRound] = useState(0);
  const deviceId = reader?.deviceId;
  const current = state?.core === core && state.deviceId === deviceId ? state : undefined;
  const unasked = threads.filter((thread) => thread.keyVersion !== null && !current?.held.has(thread.threadId) && !current?.asked.has(thread.threadId));
  const locked = !!current && threads.some((thread) => thread.keyVersion !== null && thread.lastSeq !== null && !current.held.has(thread.threadId));
  const pending = current ? unasked.map((thread) => thread.threadId).join(",") : "first";
  const lockedNow = useRef(locked);
  lockedNow.current = locked;
  const reading = useRef(false);
  // Reads in a row that found no new copy: the timer slows after LOCKED_POLL_ROUNDS (a teammate's thread never gets
  // one); focus and the foreground make it fast again.
  const idle = useRef(0);
  const ask = useCallback(() => {
    if (lockedNow.current && !reading.current && AppState.currentState === "active") setRound((n) => n + 1);
  }, []);
  useFocusEffect(useCallback(() => {
    let ticks = 0;
    const tick = () => {
      if (idle.current < LOCKED_POLL_ROUNDS || ++ticks % (LOCKED_SLOW_POLL_MS / LOCKED_POLL_MS) === 0) ask();
    };
    idle.current = 0;
    ask();
    const timer = setInterval(tick, LOCKED_POLL_MS);
    const listener = AppState.addEventListener("change", (next) => { if (next === "active") { idle.current = 0; ask(); } });
    return () => { clearInterval(timer); listener.remove(); };
  }, [ask]));
  useEffect(() => {
    if (!deviceId || (!pending && !round)) return;
    let live = true;
    reading.current = true;
    const asked = new Set(threads.map((thread) => thread.threadId));
    (async () => {
      const held = new Set<string>();
      let after: string | undefined;
      do {
        const page = await core.deviceThreadKeys(deviceId, { after, limit: 500 });
        for (const copy of page.keys) held.add(copy.threadId);
        after = page.nextAfter ?? undefined;
      } while (after && live);
      if (!live) return;
      idle.current = [...held].some((id) => !current?.held.has(id)) ? 0 : idle.current + 1;
      setState({ core, deviceId, held, asked });
    })().catch(() => live && setState({ core, deviceId, held: current?.held ?? new Set(), asked })).finally(() => { if (live) reading.current = false; });
    return () => {
      live = false;
      reading.current = false;
    };
    // `threads` is read when a read starts; `pending` and `round` say when one starts.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [core, deviceId, pending, round]);
  return current?.held;
}

/**
 * The device that approved this phone while the person has not confirmed it here (`unconfirmedApprover`): Gateway lists
 * the phone as trusted, yet it opens no key copy. Checked again with each new directory read.
 */
export function useUnconfirmedApprover(ready: Ready | undefined): E2eDevice | undefined {
  const [found, setFound] = useState<{ ready: Ready; approver?: E2eDevice }>();
  useEffect(() => {
    if (!ready || ready.reader.trust === "gateway") return;
    let live = true;
    const { deviceId, holder } = ready.reader;
    unconfirmedApprover(ready.devices, { deviceId, ...holder, holder }).then((approver) => { if (live) setFound({ ready, approver }); }, () => undefined);
    return () => {
      live = false;
    };
  }, [ready]);
  return found && found.ready === ready ? found.approver : undefined;
}

/** Titles opened this launch, by thread and the last event they were read from: memory only. */
type TitleCache = Map<string, { lastSeq: number | null; value: TitleState }>;
const titleOwners = new WeakMap<Core, Map<string, TitleCache>>();
function titleCacheFor(core: Core, ready?: Ready) {
  let devices = titleOwners.get(core);
  if (!devices) { devices = new Map(); titleOwners.set(core, devices); }
  const identity = ready ? `${ready.reader.deviceId}:${b64u(ready.reader.holder.encryptionKey)}:${b64u(ready.reader.holder.signingKey)}` : "locked";
  let cache = devices.get(identity);
  if (!cache) { cache = new Map(); devices.set(identity, cache); }
  return cache;
}
/** Title reads in flight, by cache and `threadId:lastSeq`: a rerun joins one instead of asking again. */
const titleReads = new WeakMap<TitleCache, Map<string, Promise<TitleState>>>();
function readTitle(cache: TitleCache, core: Core, ready: Ready, thread: SyncedThread): Promise<TitleState> {
  let reads = titleReads.get(cache);
  if (!reads) { reads = new Map(); titleReads.set(cache, reads); }
  const key = `${thread.threadId}:${thread.lastSeq}`;
  let read = reads.get(key);
  if (!read) {
    read = openTitle(core, ready, thread).then((value) => {
      const had = cache.get(thread.threadId);
      if (value.state !== "failed" && (had?.lastSeq ?? -1) <= (thread.lastSeq ?? -1)) cache.set(thread.threadId, { lastSeq: thread.lastSeq, value });
      return value;
    }).finally(() => reads.delete(key));
    reads.set(key, read);
  }
  return read;
}

/**
 * Opens the title of each thread `sealed` keeps, from its last event (every event carries it), a few at a time, running
 * threads first, then newest first. A title is read again when its thread has a new last event; one that failed to read
 * is also read again when `retry` changes (each new held set).
 */
export function useTitles(core: Core, ready: Ready | undefined, threads: readonly SyncedThread[], sealed: (thread: SyncedThread) => boolean, retry?: unknown): Record<string, TitleState> {
  const titleCache = titleCacheFor(core, ready);
  const [opened, setOpened] = useState<{ owner: typeof titleCache; values: Record<string, TitleState> }>({ owner: titleCache, values: {} });
  const titles = opened.owner === titleCache ? opened.values : {};
  const sealedThreads = threads.filter(sealed);
  const wanted = [...sealedThreads.filter((thread) => thread.status === "running"), ...sealedThreads.filter((thread) => thread.status !== "running")];
  const signature = wanted.map((thread) => `${thread.threadId}:${thread.lastSeq}`).join(",");
  useEffect(() => {
    if (!ready) return;
    let live = true;
    const queue = [...wanted];
    const work = async () => {
      for (let thread = queue.shift(); thread && live; thread = queue.shift()) {
        const cached = titleCache.get(thread.threadId);
        const value = cached?.lastSeq === thread.lastSeq ? cached.value : await readTitle(titleCache, core, ready, thread);
        if (!live) return;
        const id = thread.threadId;
        setOpened((current) => current.owner === titleCache && current.values[id] === value ? current : { owner: titleCache, values: { ...(current.owner === titleCache ? current.values : {}), [id]: value } });
      }
    };
    void Promise.all(Array.from({ length: TITLE_WORKERS }, work));
    return () => {
      live = false;
    };
    // `signature` names the threads and their last events; `wanted` comes from it.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [core, ready, signature, retry]);
  return titles;
}

async function openTitle(core: Core, ready: Ready, thread: SyncedThread): Promise<TitleState> {
  try {
    const page = await core.syncedEvents(thread.threadId, { before: (thread.lastSeq ?? 0) + 1, limit: 1 });
    const last = page.events.at(-1);
    if (!last) return { state: "unreadable" };
    const opened = await openSyncedEvent(threadKeys(core, ready, thread.threadId), last);
    const title = latestTitle([opened]);
    return title ? { state: "open", title, ...(waitsOnYou(opened) ? { waiting: true } : {}) } : { state: opened.state === "open" ? "unreadable" : opened.state };
  } catch {
    return { state: "failed" };
  }
}

/** Drops a deleted thread's title: nothing of it stays in memory. */
export function forgetTitle(core: Core, threadId: string): void {
  for (const cache of titleOwners.get(core)?.values() ?? []) cache.delete(threadId);
}

export interface ThreadView {
  thread?: SyncedThread;
  /** The events held, opened, in number order without a gap. */
  events: OpenedEvent[];
  /** Older events exist before the first held. */
  more: boolean;
  live: "connecting" | "live" | "reconnecting";
  deleted: boolean;
  missing: boolean;
  error?: string;
  loadingOlder: boolean;
  loadOlder: () => void;
  /**
   * This phone opens the thread's current key (its `keyVersion`). Commands need it; an unreadable last event does
   * not take it away. `undefined` while this phone checks.
   */
  keyHeld?: boolean;
  /**
   * The computer the session runs on. Its history names it; with no readable history, the device links find it
   * (`link-owner.ts`).
   */
  computerId?: string;
  /**
   * A live device link carries the session: its computer accepted this phone's link and answered the watch with its
   * control state. Commands then go over the link, so they need no key copy; the computer still checks each one.
   */
  linked: boolean;
  /** Loads again after a failed first load. */
  retry: () => void;
}

/**
 * One session: its last page from Gateway's history, opened; earlier pages on request; then its live part. While a
 * device link to its computer is live, the computer sends the events on it (no Gateway stream); otherwise Gateway's
 * stream follows, reopened after a drop. The follow restarts at once when the app returns to the foreground, so it
 * never waits out the follow's backoff. A phone with no copy of the session's key finds its computer over the links,
 * and that computer's link sends the session readable.
 */
export function useSyncedThread(core: Core, ready: Ready | undefined, threadId: string): ThreadView {
  const [thread, setThread] = useState<SyncedThread>();
  const [events, setEvents] = useState<OpenedEvent[]>([]);
  const [more, setMore] = useState(false);
  const [live, setLive] = useState<ThreadView["live"]>("connecting");
  const [deleted, setDeleted] = useState(false);
  const [missing, setMissing] = useState(false);
  const [error, setError] = useState<string>();
  const [loadingOlder, setLoadingOlder] = useState(false);
  // `missing`: Gateway had no copy for this phone, so one may come later.
  const [keyHeld, setKeyHeld] = useState<{ threadId: string; keyVersion: number; held: boolean; missing?: boolean }>();
  const [attempt, setAttempt] = useState(0);
  const keys = useRef<ThreadKeys | undefined>(undefined);
  const first = useRef<number | undefined>(undefined);
  /** The newest event held: a follow starts after it. */
  const lastSeen = useRef(-1);
  /** The loaded history's helpers, once its last page is in. */
  const [loaded, setLoaded] = useState<{
    open: (batch: Parameters<typeof openSyncedEvent>[1][]) => Promise<OpenedEvent[]>;
    summarize: (summary: SyncedThread) => void;
    gone: () => void;
    fail: (failure: unknown) => void;
    feed: ReturnType<typeof commandFeed>;
    signal: AbortSignal;
  }>();

  // Back in the foreground: restart the follow now. The stream may have dropped while the app was away.
  useEffect(() => {
    let state = AppState.currentState;
    const listener = AppState.addEventListener("change", (next) => {
      if (next === "active" && state !== "active") setAttempt((n) => n + 1);
      state = next;
    });
    return () => listener.remove();
  }, []);

  useEffect(() => {
    if (!ready) return;
    const controller = new AbortController();
    const { signal } = controller;
    const these = threadKeys(core, ready, threadId);
    keys.current = these;
    setError(undefined);
    const feed = commandFeed(core, threadId);
    const open =(batch: Parameters<typeof openSyncedEvent>[1][]) => Promise.all(batch.map((event) => openSyncedEvent(these, event)));
    // Whether this phone holds the current key: the composer unlocks on it, not on the last event's state.
    const checkKey = (summary: SyncedThread) => {
      const version = summary.keyVersion;
      if (version === null || version <= 0) return setKeyHeld({ threadId, keyVersion: version ?? 0, held: false });
      these.at(version).then(
        () => !signal.aborted && setKeyHeld({ threadId, keyVersion: version, held: true }),
        (failure: unknown) => {
          // A failed read is not a missing key: keep what is known and ask again with the next summary.
          if (!signal.aborted && failure instanceof SyncedKeyError) setKeyHeld({ threadId, keyVersion: version, held: false, missing: failure.kind === "none" });
        },
      );
    };
    const summarize = (summary: SyncedThread) => {
      setThread(summary);
      checkKey(summary);
    };
    const gone = () => {
      if (signal.aborted) return;
      forgetTitle(core, threadId);
      setEvents([]);
      setDeleted(true);
    };
    const fail = (failure: unknown) => {
      if (signal.aborted) return;
      if (failure instanceof CoreError && failure.status === 410) return gone();
      if (failure instanceof CoreError && failure.status === 404) return setMissing(true);
      setError(message(failure));
    };
    lastSeen.current = -1;
    (async () => {
      const summary = await core.syncedThread(threadId);
      if (signal.aborted) return;
      summarize(summary);
      if (summary.lastSeq !== null) {
        const page = await core.syncedEvents(threadId, { before: summary.lastSeq + 1, limit: EVENTS_PAGE });
        const opened = await open(page.events);
        if (signal.aborted) return;
        first.current = page.events[0]?.seq;
        lastSeen.current = page.events.at(-1)?.seq ?? -1;
        setEvents(opened);
        setMore(page.more);
      }
      // History is in: the follow (link or Gateway) starts after it.
      setLoaded({ open, summarize, gone, fail, feed, signal });
    })().catch(fail);
    return () => {
      controller.abort();
      setLoaded(undefined);
    };
  }, [core, ready, threadId, attempt]);

  const known = keyHeld?.threadId === threadId && keyHeld.keyVersion === (thread?.keyVersion ?? 0) ? keyHeld.held : undefined;
  const keyHeldNow = useRef(false);
  keyHeldNow.current = known === true;
  // In the background nothing follows: links close there, and Gateway's stream must not open in their place.
  const [foreground, setForeground] = useState(AppState.currentState === "active");
  useEffect(() => {
    const listener = AppState.addEventListener("change", (next) => setForeground(next === "active"));
    return () => listener.remove();
  }, []);

  // The computer the session runs on, as its history names it: its device link carries the live session.
  const named = useMemo(() => {
    const origin = latestTitle(events)?.origin;
    return origin?.kind === "computer" ? origin.computerId : undefined;
  }, [events]);
  // No key copy here, so no history names it: the computers a link reaches say which one runs it.
  const allLinks = useComputerLinks();
  const [found, setFound] = useState<{ threadId: string; computerId: string }>();
  const foundId = found?.threadId === threadId ? found.computerId : undefined;
  const asks = !named && !foundId && known === false && foreground && !!allLinks;
  useLinksVersion(asks ? allLinks : undefined);
  const candidates = asks && allLinks ? allLinks.reachable().sort().join("\n") : "";
  useEffect(() => {
    if (!asks || !allLinks) return;
    // Gateway's list of the computers whose link host is up, read once: they are asked too.
    let live = true;
    core.connectedComputers().then((answer) => {
      if (live) allLinks.noteConnected(answer.computers.map((entry) => entry.computerId));
    }, () => undefined);
    return () => {
      live = false;
    };
  }, [core, asks, allLinks, threadId, attempt]);
  useEffect(() => {
    if (!asks || !allLinks || !candidates) return;
    return findLinkComputer(allLinks, candidates.split("\n"), threadId, (computerId) => setFound({ threadId, computerId }));
  }, [asks, allLinks, candidates, threadId]);
  const computerId = named ?? foundId;

  const { links, status: linkStatus } = useComputerLink(computerId);
  // Once a link could not open, a computer that is trying again follows Gateway meanwhile instead of waiting.
  const failedLink = useRef(false);
  if (linkStatus === "live") failedLink.current = false;
  else if (linkStatus === "offline") failedLink.current = true;
  // The computer ended this session's watch for good (section 10.8): Gateway's stream follows it instead.
  const [refused, setRefused] = useState<{ threadId: string; attempt: number }>();
  const watchRefused = refused?.threadId === threadId && refused.attempt === attempt;
  const mode: "link" | "wait" | "gateway" = !foreground ? "wait"
    : linkStatus === "live" && !watchRefused ? "link"
      : linkStatus === "connecting" && !failedLink.current && !watchRefused ? "wait" : "gateway";
  // The computer answered this phone's watch on the live link: it carries the session.
  const [linkedTo, setLinkedTo] = useState<{ threadId: string; computerId: string; attempt: number }>();
  const linked = mode === "link" && linkedTo?.threadId === threadId && linkedTo.computerId === computerId && linkedTo.attempt === attempt;

  /**
   * The live part. On a live device link: the computer's watch, after the last event held (it sends the gap), and no
   * Gateway stream. Without one (the computer is off, or does not speak the link): Gateway's stream, which reads the gap
   * from history once and then follows. While a first link opens, neither.
   */
  useEffect(() => {
    if (!loaded || loaded.signal.aborted) return;
    const { open, summarize, gone, fail, feed } = loaded;
    const controller = new AbortController();
    const { signal } = controller;
    if (mode === "wait") {
      // A link that drops and resumes is not news: a session that was live stays live while it resumes.
      setLive((current) => current === "live" ? current : "connecting");
      return () => controller.abort();
    }
    if (mode === "link" && links && computerId) {
      setLive("live");
      let unwatch: (() => void) | undefined;
      let retry: ReturnType<typeof setTimeout> | undefined;
      let retries = 0;
      const watch = () => {
        // With no key copy, the history held only sealed events: the computer sends the same page again, readable.
        const after = keyHeldNow.current ? lastSeen.current : Math.min(lastSeen.current, (first.current ?? 0) - 1);
        unwatch = links.watch(computerId, threadId, after, {
          control: () => {
            if (!signal.aborted) setLinkedTo({ threadId, computerId, attempt });
          },
          events: (fresh) => {
            const opened = fresh.map(readLinkEvent);
            for (const event of opened) if (event.seq > lastSeen.current) lastSeen.current = event.seq;
            setEvents((held) => mergeEvents(held, opened));
          },
          thread: (summary) => setThread((held) => held && {
            ...held,
            ...(summary.status !== undefined ? { status: summary.status as SyncedThread["status"] } : {}),
            ...(summary.lastSeq !== undefined ? { lastSeq: summary.lastSeq } : {}),
            ...(typeof summary.model === "string" ? { model: summary.model } : {}),
            ...(typeof summary.agent === "string" ? { agent: summary.agent } : {}),
          }),
          error: (code) => {
            if (signal.aborted) return;
            unwatch?.();
            unwatch = undefined;
            // A `nexus claude` run may still be re-attaching to the computer's host: ask again, a few times.
            if (code === "unknown_thread" && retries < WATCH_RETRIES) {
              retries++;
              retry = setTimeout(() => { if (!signal.aborted) watch(); }, WATCH_RETRY_MS);
              return;
            }
            setRefused({ threadId, attempt });
          },
        });
      };
      watch();
      return () => {
        controller.abort();
        clearTimeout(retry);
        unwatch?.();
      };
    }
    let release: (() => void) | undefined;
    const closeFeed = () => {
      release?.();
      release = undefined;
    };
    void followThread({
      after: lastSeen.current,
      stream: (after, onAdvance, streamSignal, onOpen, commands) => core.streamSyncedThread(threadId, after, onAdvance, streamSignal, onOpen, undefined, commands),
      // Phone control's receipts ride this stream: the session's control reads them from the feed.
      onCommandsLive: () => {
        if (!signal.aborted) release ??= feed.open();
      },
      onCommand: (command) => {
        if (!signal.aborted) feed.publish(command);
      },
      read: (after) => core.syncedEvents(threadId, { after, limit: EVENTS_PAGE }),
      onEvents: async (fresh) => {
        const opened = await open(fresh);
        if (signal.aborted) return;
        for (const event of opened) if (event.seq > lastSeen.current) lastSeen.current = event.seq;
        setEvents((held) => mergeEvents(held, opened));
        // Status, usage and cost are readable: the header's come from Gateway.
        core.syncedThread(threadId).then((next) => !signal.aborted && summarize(next), () => undefined);
      },
      onDeleted: gone,
      onState: (state) => {
        if (state === "reconnecting") closeFeed();
        if (!signal.aborted) setLive(state);
      },
      signal,
    }).catch(fail).finally(closeFeed);
    return () => {
      controller.abort();
      closeFeed();
    };
  }, [core, threadId, loaded, mode, links, computerId, attempt]);

  const retry = useCallback(() => setAttempt((n) => n + 1), []);

  const loadOlder = useCallback(() => {
    const before = first.current;
    const these = keys.current;
    if (before === undefined || before <= 0 || !these || loadingOlder) return;
    setLoadingOlder(true);
    core
      .syncedEvents(threadId, { before, limit: EVENTS_PAGE })
      .then(async (page) => {
        const opened = await Promise.all(page.events.map((event) => openSyncedEvent(these, event)));
        if (keys.current !== these) return;
        first.current = page.events[0]?.seq ?? before;
        setEvents((held) => mergeEvents(opened, held));
        setMore(page.more);
      })
      .catch((failure: unknown) => setError(message(failure)))
      .finally(() => setLoadingOlder(false));
  }, [core, threadId, loadingOlder]);

  // No copy for this phone yet: a computer may give it one (after approval, or as it syncs). Ask now and then, and
  // load the session again when one is there.
  const waitsForCopy = known === false && !!keyHeld?.missing && !!ready && !!thread?.keyVersion;
  const version = thread?.keyVersion;
  const readerId = ready?.reader.deviceId;
  useEffect(() => {
    if (!waitsForCopy || !version || !readerId) return;
    const fetchCopy = gatewayKeyCopies(core, threadId, readerId);
    let rounds = 0;
    let asking = false;
    const timer = setInterval(() => {
      if (asking || AppState.currentState !== "active") return;
      if (++rounds > LOCKED_POLL_ROUNDS) return clearInterval(timer);
      asking = true;
      fetchCopy(version).then((copy) => { if (copy) setAttempt((n) => n + 1); }, () => undefined).finally(() => { asking = false; });
    }, LOCKED_POLL_MS);
    return () => clearInterval(timer);
  }, [core, threadId, readerId, version, waitsForCopy]);
  return { thread, events, more, live, deleted, missing, error, loadingOlder, loadOlder, keyHeld: known, computerId, linked, retry };
}
