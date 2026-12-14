import { beforeEach, expect, it, vi } from "vitest";

const disk = vi.hoisted(() => new Map<string, string>());
vi.mock("@/store", () => ({
  Storage: {
    getItemSync: (key: string) => disk.get(key) ?? null,
    setItemSync: (key: string, value: string) => void disk.set(key, value),
    removeItemSync: (key: string) => void disk.delete(key),
    setItemAsync: async (key: string, value: string) => void disk.set(key, value),
  },
}));

const { hiddenAuthors, setHiddenOwner } = await import("./use-hidden-authors");
const entry = (key: string) => ({ key, label: key, hiddenAt: "2026-12-09T10:00:00.000Z" });
const keys = () => hiddenAuthors.current().map((e) => e.key);

beforeEach(() => {
  disk.clear();
  setHiddenOwner(undefined);
});

it("keeps a hide for the account that made it, across a sign-out, and not for the next person", () => {
  setHiddenOwner("usr_ana");
  hiddenAuthors.change((list) => [...list, entry("person:bo")]);
  expect(JSON.parse(disk.get("hidden:authors:usr_ana")!)).toEqual([entry("person:bo")]);
  // Signed out (the store's sign-out keeps `hidden:authors:<user>`), then another person signs in.
  setHiddenOwner(undefined);
  expect(keys()).toEqual([]);
  setHiddenOwner("usr_cy");
  expect(keys()).toEqual([]);
  // Ana signs in again: her list is back.
  setHiddenOwner("usr_ana");
  expect(keys()).toEqual(["person:bo"]);
});

it("moves the list kept before accounts had their own into the first account that signs in", () => {
  disk.set("hidden:authors", JSON.stringify([entry("org:globex")]));
  setHiddenOwner("usr_ana");
  expect(keys()).toEqual(["org:globex"]);
  expect(disk.has("hidden:authors")).toBe(false);
  setHiddenOwner("usr_bo");
  expect(keys()).toEqual([]);
});
