// @vitest-environment happy-dom
import { act, createElement, useEffect } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { SyncedThread } from "@nexus/kit";

// A session that opened locked, before a computer gave this phone its key copy, unlocks on its own: the list asks
// again while a thread is locked, and stops once none is.

const app = vi.hoisted(() => ({ state: "active", listeners: new Set<(state: string) => void>() }));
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
vi.mock("./command-feed", () => ({ commandFeed: vi.fn() }));
vi.mock("./use-computer-links", () => ({ useComputerLink: () => ({ status: "idle" }), useComputerLinks: () => undefined, useLinksVersion: () => 0, computerLinks: () => undefined }));

vi.mock("@nexus/kit/synced-sessions", async (original) => ({
  ...(await original<typeof import("@nexus/kit/synced-sessions")>()),
  openSyncedEvent: async (_keys: unknown, event: { seq: number }) => ({ state: "open", seq: event.seq, at: 0, thread: { title: "Fix the list", projectName: "nexus" }, event: { kind: "message" } }),
}));

const { LOCKED_POLL_MS, LOCKED_SLOW_POLL_MS, useHeldThreads, useTitles } = await import("./code-reader");

const thread = (threadId: string) => ({ threadId, keyVersion: 1, lastSeq: 3 }) as SyncedThread;
let host: HTMLDivElement;
let root: Root;
let held: Set<string> | undefined;
function Probe({ core, threads }: { core: object; threads: SyncedThread[] }) {
  held = useHeldThreads(core as never, { deviceId: "dev_phone" } as never, threads);
  return null;
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  app.state = "active";
  app.listeners.clear();
  held = undefined;
  host = document.createElement("div");
  root = createRoot(host);
});
afterEach(async () => {
  await act(async () => root.unmount());
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

it("asks again while a listed thread is locked, and stops once every thread opens", async () => {
  const deviceThreadKeys = vi.fn()
    .mockResolvedValueOnce({ keys: [], nextAfter: null })
    .mockResolvedValue({ keys: [{ threadId: "t1" }], nextAfter: null });
  const core = { deviceThreadKeys };
  const threads = [thread("t1")];
  await act(async () => root.render(createElement(Probe, { core, threads })));
  await act(async () => { await vi.advanceTimersByTimeAsync(0); });
  expect(held?.has("t1")).toBe(false);
  const first = deviceThreadKeys.mock.calls.length;

  await act(async () => { await vi.advanceTimersByTimeAsync(LOCKED_POLL_MS); });
  expect(held?.has("t1")).toBe(true);
  const unlocked = deviceThreadKeys.mock.calls.length;
  expect(unlocked).toBeGreaterThan(first);

  // Nothing is locked: no more reads.
  await act(async () => { await vi.advanceTimersByTimeAsync(LOCKED_POLL_MS * 3); });
  expect(deviceThreadKeys).toHaveBeenCalledTimes(unlocked);
});

it("asks again when the app comes back to the foreground, and not in the background", async () => {
  const deviceThreadKeys = vi.fn().mockResolvedValue({ keys: [], nextAfter: null });
  const core = { deviceThreadKeys };
  await act(async () => root.render(createElement(Probe, { core, threads: [thread("t1")] })));
  await act(async () => { await vi.advanceTimersByTimeAsync(0); });
  const before = deviceThreadKeys.mock.calls.length;

  app.state = "background";
  await act(async () => { await vi.advanceTimersByTimeAsync(LOCKED_POLL_MS * 2); });
  expect(deviceThreadKeys).toHaveBeenCalledTimes(before);

  app.state = "active";
  await act(async () => { for (const listener of app.listeners) listener("active"); await vi.advanceTimersByTimeAsync(0); });
  expect(deviceThreadKeys.mock.calls.length).toBeGreaterThan(before);
});

it("keeps asking at a slow rate after the fast rounds while a thread stays locked", async () => {
  const deviceThreadKeys = vi.fn().mockResolvedValue({ keys: [], nextAfter: null });
  await act(async () => root.render(createElement(Probe, { core: { deviceThreadKeys }, threads: [thread("t1")] })));
  const ticks = async (count: number) => {
    for (let i = 0; i < count; i++) await act(async () => { await vi.advanceTimersByTimeAsync(LOCKED_POLL_MS); });
  };
  await ticks(50);
  const slowed = deviceThreadKeys.mock.calls.length;
  expect(slowed).toBeGreaterThanOrEqual(40);
  await ticks((LOCKED_SLOW_POLL_MS / LOCKED_POLL_MS) * 3);
  expect(deviceThreadKeys).toHaveBeenCalledTimes(slowed + 3);

  app.state = "background";
  await ticks((LOCKED_SLOW_POLL_MS / LOCKED_POLL_MS) * 3);
  expect(deviceThreadKeys).toHaveBeenCalledTimes(slowed + 3);
  // Off screen (the focus effect's cleanup): no timer is left.
  app.state = "active";
  await act(async () => root.render(null));
  await ticks((LOCKED_SLOW_POLL_MS / LOCKED_POLL_MS) * 3);
  expect(deviceThreadKeys).toHaveBeenCalledTimes(slowed + 3);
});

it("does not ask again when the list is read again", async () => {
  const deviceThreadKeys = vi.fn().mockResolvedValue({ keys: [], nextAfter: null });
  const core = { deviceThreadKeys };
  await act(async () => root.render(createElement(Probe, { core, threads: [thread("t1")] })));
  await act(async () => { await vi.advanceTimersByTimeAsync(0); });
  const before = deviceThreadKeys.mock.calls.length;
  await act(async () => root.render(createElement(Probe, { core, threads: [thread("t1")] })));
  await act(async () => { await vi.advanceTimersByTimeAsync(0); });
  expect(deviceThreadKeys).toHaveBeenCalledTimes(before);
});

const ready = {
  kind: "ready",
  reader: { deviceId: "dev_phone", holder: { encryptionKey: new Uint8Array([1]), signingKey: new Uint8Array([2]) } },
  devices: [],
} as never;
let titles: Record<string, { state: string }> = {};
function TitlesProbe({ core, threads, retry }: { core: object; threads: SyncedThread[]; retry: unknown }) {
  titles = useTitles(core as never, ready, threads, () => true, retry);
  return null;
}

it("reads a title that failed again with the next held set, and not one that opened", async () => {
  const syncedEvents = vi.fn()
    .mockRejectedValueOnce(new Error("offline"))
    .mockResolvedValue({ events: [{ seq: 3 }], more: false });
  const core = { syncedEvents };
  const threads = [thread("t1")];
  await act(async () => root.render(createElement(TitlesProbe, { core, threads, retry: new Set() })));
  await act(async () => { await vi.advanceTimersByTimeAsync(0); });
  expect(titles.t1?.state).toBe("failed");

  await act(async () => root.render(createElement(TitlesProbe, { core, threads, retry: new Set(["t1"]) })));
  await act(async () => { await vi.advanceTimersByTimeAsync(0); });
  expect(titles.t1?.state).toBe("open");

  await act(async () => root.render(createElement(TitlesProbe, { core, threads, retry: new Set(["t1"]) })));
  await act(async () => { await vi.advanceTimersByTimeAsync(0); });
  expect(syncedEvents).toHaveBeenCalledTimes(2);
});

it("opens running threads' titles first", async () => {
  const syncedEvents = vi.fn().mockResolvedValue({ events: [{ seq: 3 }], more: false });
  const threads = [...Array.from({ length: 8 }, (_, i) => thread(`idle${i}`)), { ...thread("run"), status: "running" } as SyncedThread];
  await act(async () => root.render(createElement(TitlesProbe, { core: { syncedEvents }, threads, retry: undefined })));
  await act(async () => { await vi.advanceTimersByTimeAsync(0); });
  expect(syncedEvents.mock.calls[0]?.[0]).toBe("run");
});
