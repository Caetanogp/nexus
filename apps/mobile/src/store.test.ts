import { beforeEach, expect, it, vi } from "vitest";

const disk = vi.hoisted(() => new Map<string, string>());
vi.mock("expo-sqlite/kv-store", () => {
  const storage = {
    getItemSync: (key: string) => disk.get(key) ?? null,
    setItemSync: (key: string, value: string) => void disk.set(key, value),
    removeItemSync: (key: string) => void disk.delete(key),
    getAllKeysSync: () => [...disk.keys()],
  };
  return { default: storage, SQLiteStorage: class {} };
});
vi.mock("./development", () => ({ DEVELOPMENT_GATEWAY: undefined }));

const { forgetAll } = await import("./store");

beforeEach(() => disk.clear());

it("keeps each account's hidden list at sign-out, with the device's own keys, and forgets the rest", () => {
  for (const key of ["pref:appearance", "device-trust:scope", "hidden:authors:usr_ana", "hidden:authors:usr_bo", "hidden:authors", "cache:acme:chats", "draft:acme:chat_1", "recent:orgs"]) {
    disk.set(key, "[]");
  }
  forgetAll();
  expect([...disk.keys()].sort()).toEqual(["device-trust:scope", "hidden:authors:usr_ana", "hidden:authors:usr_bo", "pref:appearance"]);
});
