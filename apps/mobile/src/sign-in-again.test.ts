import type { CoreClient } from "@nexus/kit";
import type { DeviceKey } from "@nexus/kit/e2e";
import { fixtureDevice, fixtureDeviceKey, FIXTURE } from "@nexus/kit/synced-fixture";
import { beforeEach, describe, expect, it, vi } from "vitest";

const keys = vi.hoisted(() => ({ stored: undefined as DeviceKey | undefined, created: 0 }));
vi.mock("./device-key", () => ({
  loadDeviceKey: async () => keys.stored,
  createDeviceKey: async () => { keys.created++; throw new Error("A new device key was made"); },
}));
vi.mock("./code-reader", () => ({ DEVICE_NAME: "Phone" }));

const { phoneIdentity } = await import("./server-identity");
const { OTHER_ACCOUNT, signInAgain } = await import("./sign-in-again");

type Saved = { gateway: string; token: string; user?: string; org?: string; signedInAt?: string; provider?: "google" };
const old: Saved = { gateway: "https://gateway.test", token: "old-token", user: "person", org: "acme", signedInAt: "2026-12-14T08:00:00Z", provider: "google" };
const now = Date.parse("2026-12-16T12:00:00Z");

/** A signed-in client: its token, the person's devices, and the devices it registered. */
function client(token: string) {
  const registered: unknown[] = [];
  const core = {
    token,
    e2eDevices: async () => ({ devices: [fixtureDevice({ state: "pending" })] }),
    registerE2eDevice: async (device: unknown) => { registered.push(device); },
  };
  return { core: core as unknown as CoreClient, registered };
}

function renew(granted: { user?: string; token: string } | undefined) {
  let kept: Saved = old;
  const retired: string[] = [];
  const done = signInAgain<Saved>({
    saved: old,
    provider: "google",
    authorize: async () => granted && { access_token: granted.token, expires_at: "2026-12-17T12:00:00Z", tenant: { id: "t1", slug: "acme" }, user: granted.user ? { id: granted.user } : null },
    keep: async (next) => { kept = next; },
    retire: async (token) => { retired.push(token); },
    uiOrigin: () => undefined,
    now: () => now,
  });
  return { done, kept: () => kept, retired };
}

beforeEach(async () => {
  keys.stored = await fixtureDeviceKey();
  keys.created = 0;
});

describe("signInAgain", () => {
  it("renews the sign-in in place: the same device id after, with no new key and no new device", async () => {
    const before = await phoneIdentity(client(old.token).core);
    const run = renew({ user: "person", token: "new-token" });
    expect(await run.done).toBe(true);
    expect(run.kept()).toMatchObject({ token: "new-token", user: "person", signedInAt: new Date(now).toISOString(), provider: "google" });
    // The old token is given up only after the new one is kept.
    expect(run.retired).toEqual(["old-token"]);

    const renewed = client(run.kept().token);
    const after = await phoneIdentity(renewed.core);
    expect(after.deviceId).toBe(before.deviceId);
    expect(after.deviceId).toBe(FIXTURE.deviceId);
    expect(renewed.registered).toEqual([]);
    expect(keys.created).toBe(0);
  });

  it("refuses another account, gives up its token, and keeps the sign-in it had", async () => {
    const run = renew({ user: "someone-else", token: "their-token" });
    await expect(run.done).rejects.toThrow(OTHER_ACCOUNT);
    expect(run.kept()).toBe(old);
    expect(run.retired).toEqual(["their-token"]);
  });

  it("changes nothing when the person closes the sheet", async () => {
    const run = renew(undefined);
    expect(await run.done).toBe(false);
    expect(run.kept()).toBe(old);
    expect(run.retired).toEqual([]);
  });
});
