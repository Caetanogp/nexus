import { describe, expect, it, vi } from "vitest";
import { type LinkSocketNative, type LinkSocketNativeEvents, pinnedLinkSockets } from "./pinned-link-socket";

/** A native module the test drives: it records calls and emits events on request. */
function fakeNative(options: { refuse?: string } = {}) {
  const listeners = new Map<string, Set<(event: never) => void>>();
  const calls: Array<[string, ...unknown[]]> = [];
  const native: LinkSocketNative = {
    open(id, url, pin) {
      calls.push(["open", id, url, pin]);
      if (options.refuse) throw new Error(options.refuse);
    },
    send(id, data) { calls.push(["send", id, Array.from(data)]); },
    close(id, code, reason) { calls.push(["close", id, code, reason]); },
    addListener(event, listener) {
      const set = listeners.get(event) ?? new Set();
      set.add(listener as (event: never) => void);
      listeners.set(event, set);
      return { remove: () => set.delete(listener as (event: never) => void) };
    },
  };
  const emit = <E extends keyof LinkSocketNativeEvents>(event: E, body: LinkSocketNativeEvents[E]) => {
    for (const listener of listeners.get(event) ?? []) listener(body as never);
  };
  return { native, calls, emit, listeners };
}

const ADDRESS = "wss://10.0.0.2:5000/v1/link";
const PIN = "pin";

describe("pinnedLinkSockets", () => {
  it("opens with the pin, carries binary frames both ways as ArrayBuffer and Uint8Array, and closes", () => {
    const fake = fakeNative();
    const open = pinnedLinkSockets(fake.native);
    const socket = open(ADDRESS, PIN);
    expect(fake.calls).toEqual([["open", "link-1", ADDRESS, PIN]]);
    expect(socket.readyState).toBe(0);
    expect(() => socket.send(new Uint8Array([1]))).toThrow();

    const onopen = vi.fn();
    const onmessage = vi.fn();
    const onclose = vi.fn();
    socket.onopen = onopen;
    socket.onmessage = onmessage;
    socket.onclose = onclose;
    fake.emit("open", { id: "link-1" });
    expect(onopen).toHaveBeenCalledOnce();
    expect(socket.readyState).toBe(1);

    socket.send(new Uint8Array([1, 2, 3]));
    socket.send(new Uint8Array([9, 8]).buffer);
    expect(fake.calls.slice(1)).toEqual([["send", "link-1", [1, 2, 3]], ["send", "link-1", [9, 8]]]);

    // A view into a larger buffer arrives as an ArrayBuffer of its own bytes.
    const backing = new Uint8Array([0, 4, 5, 6, 0]);
    fake.emit("message", { id: "link-1", data: backing.subarray(1, 4) });
    const data = (onmessage.mock.calls[0]![0] as { data: unknown }).data;
    expect(data).toBeInstanceOf(ArrayBuffer);
    expect(Array.from(new Uint8Array(data as ArrayBuffer))).toEqual([4, 5, 6]);

    // Events for another socket are not this one's.
    fake.emit("message", { id: "link-2", data: new Uint8Array([7]) });
    expect(onmessage).toHaveBeenCalledOnce();

    socket.close(1000);
    expect(socket.readyState).toBe(2);
    expect(fake.calls.at(-1)).toEqual(["close", "link-1", 1000, ""]);
    socket.close(1000);
    expect(fake.calls.filter((call) => call[0] === "close")).toHaveLength(1);
    fake.emit("close", { id: "link-1", code: 1000, reason: "" });
    expect(socket.readyState).toBe(3);
    expect(onclose).toHaveBeenCalledWith({ code: 1000, reason: "" });
    // Gone: a late event does nothing.
    fake.emit("close", { id: "link-1", code: 1001 });
    expect(onclose).toHaveBeenCalledOnce();
  });

  it("reports a failure (a pin that does not match) as an error with its message, then a close 1006", () => {
    const fake = fakeNative();
    const socket = pinnedLinkSockets(fake.native)(ADDRESS, PIN);
    const order: string[] = [];
    socket.onerror = ((event: { message: string }) => order.push(`error:${event.message}`)) as never;
    socket.onclose = ((event: { code: number }) => order.push(`close:${event.code}`)) as never;
    fake.emit("error", { id: "link-1", message: "TLS failed" });
    expect(order).toEqual(["error:TLS failed", "close:1006"]);
    expect(socket.readyState).toBe(3);
  });

  it("fails on the next turn when the module refuses to open, so the link's handlers hear it", async () => {
    vi.useFakeTimers();
    try {
      const fake = fakeNative({ refuse: "bad pin" });
      const socket = pinnedLinkSockets(fake.native)(ADDRESS, PIN);
      const onerror = vi.fn();
      const onclose = vi.fn();
      socket.onerror = onerror;
      socket.onclose = onclose;
      await vi.advanceTimersByTimeAsync(0);
      expect(onerror).toHaveBeenCalledWith({ message: "bad pin" });
      expect(onclose).toHaveBeenCalledWith({ code: 1006, reason: "" });
    } finally {
      vi.useRealTimers();
    }
  });

  it("listens to the module once, and gives each socket its own id", () => {
    const fake = fakeNative();
    const open = pinnedLinkSockets(fake.native);
    open(ADDRESS, PIN);
    open(ADDRESS, PIN);
    expect(fake.calls.map((call) => call[1])).toEqual(["link-1", "link-2"]);
    expect([...fake.listeners.values()].map((set) => set.size)).toEqual([1, 1, 1, 1]);
  });
});
