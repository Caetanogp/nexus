import { describe, expect, it } from "vitest";
import { HIDDEN_PREFIX, LEGACY_HIDDEN_KEY, hiddenKey, keptOnSignOut, migrateHidden, type HiddenStorage } from "./hidden-store";

const disk = (entries: Record<string, string> = {}) => {
  const map = new Map(Object.entries(entries));
  const storage: HiddenStorage = {
    getItemSync: (key) => map.get(key) ?? null,
    setItemSync: (key, value) => void map.set(key, value),
    removeItemSync: (key) => void map.delete(key),
  };
  return { map, storage };
};
const entry = (key: string) => ({ key, label: key, hiddenAt: "2026-12-09T10:00:00.000Z" });

describe("the hidden list's place on the device", () => {
  it("keys the list by account, so another person on the phone starts empty", () => {
    expect(hiddenKey("usr_ana")).toBe("hidden:authors:usr_ana");
    expect(hiddenKey("usr_bo")).not.toBe(hiddenKey("usr_ana"));
    // Before the person's id is known, the unscoped key, which the first account takes.
    expect(hiddenKey(undefined)).toBe(LEGACY_HIDDEN_KEY);
    expect(hiddenKey("")).toBe(LEGACY_HIDDEN_KEY);
  });

  it("keeps each account's list at sign-out, and drops the unscoped one", () => {
    expect(keptOnSignOut(`${HIDDEN_PREFIX}usr_ana`)).toBe(true);
    expect(keptOnSignOut(LEGACY_HIDDEN_KEY)).toBe(false);
    expect(keptOnSignOut("cache:acme:chats")).toBe(false);
  });

  it("moves the list from before into the account's, keeping what the account had", () => {
    const { map, storage } = disk({
      [LEGACY_HIDDEN_KEY]: JSON.stringify([entry("org:globex"), entry("person:bo")]),
      "hidden:authors:usr_ana": JSON.stringify([entry("person:bo"), entry("page:pag_1")]),
    });
    migrateHidden(storage, "usr_ana");
    expect(map.has(LEGACY_HIDDEN_KEY)).toBe(false);
    expect(JSON.parse(map.get("hidden:authors:usr_ana")!).map((e: { key: string }) => e.key)).toEqual(["person:bo", "page:pag_1", "org:globex"]);
    // The next account finds nothing to take.
    migrateHidden(storage, "usr_bo");
    expect(map.has("hidden:authors:usr_bo")).toBe(false);
  });

  it("moves nothing until the person's id is known, or when there is no list from before", () => {
    const { map, storage } = disk({ [LEGACY_HIDDEN_KEY]: JSON.stringify([entry("org:globex")]) });
    migrateHidden(storage, undefined);
    expect(map.has(LEGACY_HIDDEN_KEY)).toBe(true);
    const empty = disk();
    migrateHidden(empty.storage, "usr_ana");
    expect(empty.map.size).toBe(0);
  });
});
