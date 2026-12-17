import { describe, expect, it, vi } from "vitest";
import { consentStep, consentStore, FRESH_SIGN_IN_MS } from "./remote-control-consent";

const now = Date.parse("2026-12-16T12:00:00Z");
const ago = (ms: number) => new Date(now - ms).toISOString();

describe("consentStep", () => {
  it("asks with a sign-in from the last 18 hours, and asks for a sign-in otherwise", () => {
    expect(consentStep(false, ago(FRESH_SIGN_IN_MS - 60_000), now)).toBe("ask");
    expect(consentStep(false, ago(FRESH_SIGN_IN_MS), now)).toBe("sign_in_again");
    // A sign-in kept before the phone recorded its time, or one dated in the future.
    expect(consentStep(false, undefined, now)).toBe("sign_in_again");
    expect(consentStep(false, ago(-60_000), now)).toBe("sign_in_again");
  });

  it("keeps consent already given, however old the sign-in", () => {
    expect(consentStep(true, ago(FRESH_SIGN_IN_MS * 10), now)).toBe("on");
  });
});

function memory(stored = false, failRead = false) {
  const storage = {
    value: stored,
    read: vi.fn(async () => { if (failRead) throw new Error("Keychain locked"); return storage.value; }),
    write: vi.fn(async () => { storage.value = true; }),
    clear: vi.fn(async () => { storage.value = false; }),
  };
  return storage;
}

describe("consentStore", () => {
  it("is unknown until read, then follows what this phone stored", async () => {
    const store = consentStore(memory(true));
    expect(store.given()).toBeUndefined();
    await store.load();
    expect(store.given()).toBe(true);
  });

  it("reads a failed Keychain read as no consent", async () => {
    const store = consentStore(memory(true, true));
    await store.load();
    expect(store.given()).toBe(false);
  });

  it("stores the person's Enable only with a fresh sign-in, and tells its listeners", async () => {
    const storage = memory();
    const store = consentStore(storage);
    await store.load();
    const heard = vi.fn();
    store.subscribe(heard);

    expect(await store.grant(ago(FRESH_SIGN_IN_MS + 1), now)).toBe(false);
    expect(storage.write).not.toHaveBeenCalled();
    expect(store.given()).toBe(false);

    expect(await store.grant(ago(60_000), now)).toBe(true);
    expect(storage.value).toBe(true);
    expect(store.given()).toBe(true);
    expect(heard).toHaveBeenCalledTimes(1);
  });

  it("forgets on sign-out, even when a read from before it ends later", async () => {
    const storage = memory(true);
    let finish: (value: boolean) => void = () => undefined;
    storage.read.mockImplementationOnce(() => new Promise<boolean>((resolve) => { finish = resolve; }));
    const store = consentStore(storage);
    const reading = store.load();
    await store.forget();
    finish(true);
    await reading;
    expect(storage.value).toBe(false);
    expect(store.given()).toBe(false);
  });
});
