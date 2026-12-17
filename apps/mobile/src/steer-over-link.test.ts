// @vitest-environment happy-dom
import { act, createElement, useEffect } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { ThreadView } from "./code-reader";

// A phone with no copy of a session's key: its history names no computer, so the device links say which computer
// runs the session, and that computer's link carries it readable and steerable. With no live link, nothing changes.

type Listener = { control?: (control: { threadId: string; enabled: boolean }) => void; error?: (code: string, message: string) => void; events?: (events: object[]) => void };
const app = vi.hoisted(() => ({ state: "active", listeners: new Set<(state: string) => void>() }));
const link = vi.hoisted(() => ({
  reachable: [] as string[],
  live: new Set<string>(),
  connected: [] as string[],
  watches: [] as { computerId: string; threadId: string; after: number; listener: Listener; ended: boolean }[],
  acquired: new Map<string, number>(),
}));
vi.mock("react-native", () => ({
  Platform: { OS: "ios" },
  AppState: {
    get currentState() { return app.state; },
    addEventListener: (_: string, listener: (state: string) => void) => { app.listeners.add(listener); return { remove: () => app.listeners.delete(listener) }; },
  },
}));
vi.mock("expo-router", () => ({ useFocusEffect: (effect: () => void | (() => void)) => useEffect(effect, [effect]) }));
vi.mock("./device-key", () => ({ createDeviceKey: vi.fn(), forgetDeviceKey: vi.fn(), loadDeviceKey: vi.fn() }));
vi.mock("./gateway-device", () => ({ ensureGatewayDevice: vi.fn(), needsGatewayRegistration: () => false }));
vi.mock("./command-feed", () => ({ commandFeed: () => ({ open: () => () => undefined, publish: vi.fn() }) }));
vi.mock("./use-computer-links", async () => {
  const { useSyncExternalStore } = await import("react");
  const heard = new Set<() => void>();
  let version = 0;
  const links = {
    reachable: () => [...link.reachable],
    noteConnected: (ids: Iterable<string>) => {
      link.reachable = [...new Set([...link.reachable, ...ids])];
      version++;
      for (const listener of heard) listener();
    },
    acquire: (computerId: string) => {
      link.acquired.set(computerId, (link.acquired.get(computerId) ?? 0) + 1);
      return () => link.acquired.set(computerId, link.acquired.get(computerId)! - 1);
    },
    watch: (computerId: string, threadId: string, after: number, listener: Listener) => {
      const entry = { computerId, threadId, after, listener, ended: false };
      link.watches.push(entry);
      return () => { entry.ended = true; };
    },
  };
  return {
    useComputerLink: (computerId?: string) => ({ links, status: computerId && link.live.has(computerId) ? "live" : "idle" }),
    useComputerLinks: () => links,
    useLinksVersion: (watched?: object) => useSyncExternalStore(
      (listener) => { if (!watched) return () => undefined; heard.add(listener); return () => heard.delete(listener); },
      () => version,
    ),
    computerLinks: () => links,
  };
});
vi.mock("@nexus/kit/synced-follow", () => ({ followThread: () => new Promise(() => undefined) }));
vi.mock("@nexus/kit/synced-sessions", async (importOriginal) => {
  const real = await importOriginal<typeof import("@nexus/kit/synced-sessions")>();
  // No copy of the session's key on this phone: every event from Gateway stays sealed.
  class ThreadKeys {
    constructor(readonly threadId: string) {}
    at() { return Promise.reject(new real.SyncedKeyError("none")); }
  }
  return {
    ...real,
    ThreadKeys,
    gatewayKeyCopies: () => async () => undefined,
    openSyncedEvent: async (_keys: unknown, event: { seq: number }) => ({ seq: event.seq, at: 0, state: "no-key" }),
    readLinkEvent: (event: { seq: number }) => ({ seq: event.seq, state: "open", at: 0 }),
  };
});
vi.mock("./code-sessions", async (importOriginal) => {
  const real = await importOriginal<typeof import("./code-sessions")>();
  // The events this phone opens name no computer.
  return { ...real, latestTitle: () => undefined };
});

const { useSyncedThread } = await import("./code-reader");

const ready = { kind: "ready", reader: { deviceId: "dev_phone", holder: {} }, devices: [] };
let host: HTMLDivElement;
let root: Root;
let view: ThreadView | undefined;
function Probe({ core }: { core: object }) {
  view = useSyncedThread(core as never, ready as never, "t1");
  return null;
}
const core = () => ({
  syncedThread: vi.fn().mockResolvedValue({ threadId: "t1", keyVersion: 1, lastSeq: 9 }),
  syncedEvents: vi.fn().mockResolvedValue({ threadId: "t1", events: [5, 6, 7, 8, 9].map((seq) => ({ seq })), more: true }),
  connectedComputers: vi.fn(async () => ({ computers: link.connected.map((computerId) => ({ computerId })) })),
});

beforeEach(() => {
  vi.useFakeTimers();
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  app.state = "active";
  app.listeners.clear();
  link.reachable = [];
  link.live = new Set();
  link.connected = [];
  link.watches = [];
  link.acquired = new Map();
  view = undefined;
  host = document.createElement("div");
  root = createRoot(host);
});
afterEach(async () => {
  await act(async () => root.unmount());
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

const tick = (ms = 0) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });

it("finds the session's computer over its link, shows the session from it, and lets the phone steer it", async () => {
  link.reachable = ["c1"];
  link.connected = ["c2"];
  link.live = new Set(["c1", "c2"]);
  const client = core();
  await act(async () => root.render(createElement(Probe, { core: client })));
  await tick();
  expect(view?.keyHeld).toBe(false);
  expect(client.connectedComputers).toHaveBeenCalledTimes(1);
  // Each computer a link reaches is asked, with a watch that wants no backlog. Gateway's list adds c2, so the asks
  // start again with it.
  const asked = link.watches.filter((watch) => watch.after === Number.MAX_SAFE_INTEGER && !watch.ended);
  expect(asked.map((watch) => watch.computerId).sort()).toEqual(["c1", "c2"]);
  expect(view?.linked).toBe(false);

  // c1 runs no such session; c2 answers with its control state.
  await act(async () => asked.find((watch) => watch.computerId === "c1")!.listener.error?.("unknown_thread", "No such session."));
  expect(view?.computerId).toBeUndefined();
  await act(async () => asked.find((watch) => watch.computerId === "c2")!.listener.control?.({ threadId: "t1", enabled: true }));
  await tick();
  expect(view?.computerId).toBe("c2");
  expect(link.watches.filter((watch) => watch.after === Number.MAX_SAFE_INTEGER).every((watch) => watch.ended)).toBe(true);
  expect([...link.acquired.values()].every((count) => count === 0)).toBe(true);

  // The reader's watch asks c2 for the page the history held sealed.
  const reader = link.watches.at(-1)!;
  expect(reader).toMatchObject({ computerId: "c2", threadId: "t1", after: 4 });
  await act(async () => reader.listener.control?.({ threadId: "t1", enabled: true }));
  expect(view?.linked).toBe(true);
  await act(async () => reader.listener.events?.([5, 6, 7, 8, 9, 10].map((seq) => ({ seq }))));
  expect(view?.events.map((event) => event.state)).toEqual(Array(6).fill("open"));
});

it("stays locked and asks no link when no link reaches a computer", async () => {
  const client = core();
  await act(async () => root.render(createElement(Probe, { core: client })));
  await tick();
  expect(view?.keyHeld).toBe(false);
  expect(client.connectedComputers).toHaveBeenCalledTimes(1);
  expect(link.watches).toEqual([]);
  expect(view?.computerId).toBeUndefined();
  expect(view?.linked).toBe(false);
  expect(view?.events.map((event) => event.state)).toEqual(Array(5).fill("no-key"));
});

it("does not unlock on a computer whose link is not live, even once it is found", async () => {
  link.reachable = ["c1"];
  const client = core();
  await act(async () => root.render(createElement(Probe, { core: client })));
  await tick();
  await act(async () => link.watches[0]!.listener.control?.({ threadId: "t1", enabled: true }));
  await tick();
  expect(view?.computerId).toBe("c1");
  // No live link to c1: no reader watch on it, and the composer stays locked.
  expect(link.watches).toHaveLength(1);
  expect(view?.linked).toBe(false);
});
