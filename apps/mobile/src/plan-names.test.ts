import { planName } from "@nexus/kit";
import { afterEach, describe, expect, it, vi } from "vitest";
import { CATALOG_TIMEOUT_MS, forgetPlanNames, readPlanNames } from "./plan-names";

const HOUR = 60 * 60_000;
const previousList = { version: "v3", legacy_names: {} };
const newList = { version: "v4", legacy_names: { plus: "Lite", pro: "Plus", teams_plus: "Teams Lite", teams_pro: "Teams Plus" } };
const core = (answer: () => Promise<unknown>) => ({ plansCatalog: vi.fn((_signal?: AbortSignal) => answer()) });

afterEach(() => {
  forgetPlanNames();
  vi.useRealTimers();
});

describe("readPlanNames", () => {
  it("keeps each plan's own name while Gateway sells the previous list", async () => {
    await readPlanNames(core(async () => previousList));
    expect(["plus", "pro", "teams_pro"].map((key) => planName(key))).toEqual(["Plus", "Pro", "Teams Pro"]);
  });

  it("takes the catalogue's names once Gateway sells the new list, and reads it again an hour later", async () => {
    const gateway = core(async () => newList);
    await readPlanNames(gateway, 0);
    await readPlanNames(gateway, HOUR - 1);
    expect(gateway.plansCatalog).toHaveBeenCalledTimes(1);
    expect(["plus", "pro", "teams_pro"].map((key) => planName(key))).toEqual(["Lite", "Plus", "Teams Plus"]);
    await readPlanNames(core(async () => previousList), HOUR);
    expect(planName("pro")).toBe("Pro");
  });

  it("renames nothing when the catalogue fails before any answer, and asks again next time", async () => {
    const down = core(() => Promise.reject(new Error("502")));
    await expect(readPlanNames(down, 0)).resolves.toBeUndefined();
    expect(planName("pro")).toBe("Pro");
    await readPlanNames(down, 1);
    expect(down.plansCatalog).toHaveBeenCalledTimes(2);
  });

  it("keeps the last names through an outage or an answer that is not a catalogue", async () => {
    await readPlanNames(core(async () => newList), 0);
    await readPlanNames(core(() => Promise.reject(new Error("offline"))), HOUR);
    expect(planName("pro")).toBe("Plus");
    await readPlanNames(core(async () => ({ error: "nope" })), 2 * HOUR);
    expect(planName("pro")).toBe("Plus");
  });

  it("gives up on a slow catalogue", async () => {
    vi.useFakeTimers();
    const slow = core(() => new Promise(() => {}));
    slow.plansCatalog.mockImplementation(
      (signal?: AbortSignal) => new Promise((_, reject) => signal?.addEventListener("abort", () => reject(new Error("aborted")))),
    );
    const read = readPlanNames(slow, 0);
    await vi.advanceTimersByTimeAsync(CATALOG_TIMEOUT_MS);
    await expect(read).resolves.toBeUndefined();
    expect(planName("pro")).toBe("Pro");
  });
});
