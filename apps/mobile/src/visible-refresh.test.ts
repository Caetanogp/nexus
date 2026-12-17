import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { COMPUTERS_REFRESH_MS, refreshWhileVisible, type AppStateSource } from "./visible-refresh";

function appState(initial: string) {
  const listeners = new Set<(state: string) => void>();
  const source: AppStateSource = {
    currentState: initial,
    addEventListener: (_type, listener) => { listeners.add(listener); return { remove: () => listeners.delete(listener) }; },
  };
  const change = (state: string) => { source.currentState = state; for (const listener of listeners) listener(state); };
  return { source, change, listeners };
}

describe("refreshing while a screen shows", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("reads at once and every 30 s while active, stops in the background, and starts again in the foreground", () => {
    const refresh = vi.fn();
    const app = appState("active");
    const stop = refreshWhileVisible(refresh, app.source, COMPUTERS_REFRESH_MS);
    expect(refresh).toHaveBeenCalledTimes(1);
    vi.advanceTimersByTime(COMPUTERS_REFRESH_MS * 2);
    expect(refresh).toHaveBeenCalledTimes(3);
    app.change("background");
    vi.advanceTimersByTime(COMPUTERS_REFRESH_MS * 5);
    expect(refresh).toHaveBeenCalledTimes(3);
    app.change("active");
    expect(refresh).toHaveBeenCalledTimes(4);
    vi.advanceTimersByTime(COMPUTERS_REFRESH_MS);
    expect(refresh).toHaveBeenCalledTimes(5);
    // The screen blurred: no timer and no listener stay behind.
    stop();
    vi.advanceTimersByTime(COMPUTERS_REFRESH_MS * 5);
    app.change("active");
    expect(refresh).toHaveBeenCalledTimes(5);
    expect(app.listeners.size).toBe(0);
  });

  it("starts no timer when the screen shows in the background, and keeps one timer across repeated foregrounds", () => {
    const refresh = vi.fn();
    const app = appState("background");
    const stop = refreshWhileVisible(refresh, app.source, COMPUTERS_REFRESH_MS);
    vi.advanceTimersByTime(COMPUTERS_REFRESH_MS * 3);
    expect(refresh).toHaveBeenCalledTimes(1);
    app.change("active");
    app.change("active");
    expect(refresh).toHaveBeenCalledTimes(3);
    vi.advanceTimersByTime(COMPUTERS_REFRESH_MS);
    expect(refresh).toHaveBeenCalledTimes(4);
    stop();
  });

  it("with no interval, reads only at the start and on each return to the foreground", () => {
    const refresh = vi.fn();
    const app = appState("active");
    const stop = refreshWhileVisible(refresh, app.source);
    vi.advanceTimersByTime(COMPUTERS_REFRESH_MS * 3);
    expect(refresh).toHaveBeenCalledTimes(1);
    app.change("inactive");
    app.change("active");
    expect(refresh).toHaveBeenCalledTimes(2);
    stop();
  });
});
