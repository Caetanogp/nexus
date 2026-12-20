import { applyChanges, emptyMemoryState, enqueueEdit, type ProjectNote } from "@nexus/kit";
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
const { forgetMissingProjects, forgetProjectNotes, loadMemory, memoryKey, saveMemory } = await import("./project-memory-store");

const ana = { gateway: "https://api.nexus.inc", user: "usr_ana", tenant: "ten_acme" };
const note: ProjectNote = { id: "n1", revision: 2, title: "Release", body: "steps", tags: [], updatedAt: "2026-12-19T12:00:00.000Z" };
const synced = () => enqueueEdit(applyChanges({ ...emptyMemoryState(), generation: 1 }, [{ kind: "upsert", note }], "cur", 1), { opId: "op", noteId: "n1" }, { title: "Release", body: "mine", tags: [] }, { revision: 2, generation: 1 }, 1);

beforeEach(() => disk.clear());

it("keeps one copy per account and project, and none before the account is known", () => {
  expect(memoryKey({ ...ana, user: "" }, "prj_1")).toBeUndefined();
  const key = memoryKey(ana, "prj_1")!;
  saveMemory(key, synced());
  expect(loadMemory(key)).toEqual(synced());
  expect(loadMemory(memoryKey({ ...ana, tenant: "ten_other" }, "prj_1")!)).toEqual(emptyMemoryState());
  expect(loadMemory(memoryKey(ana, "prj_2")!)).toEqual(emptyMemoryState());
});

it("goes at sign-out", () => {
  saveMemory(memoryKey(ana, "prj_1")!, synced());
  forgetAll();
  expect([...disk.keys()]).toEqual([]);
});

it("forgets the notes of a project that left the list, or whose access ended, and holds the outbox", () => {
  const kept = memoryKey(ana, "prj_1")!;
  const removed = memoryKey(ana, "prj_2")!;
  const revoked = memoryKey(ana, "prj_3")!;
  const bo = memoryKey({ ...ana, user: "usr_bo" }, "prj_2")!;
  for (const key of [kept, removed, revoked, bo]) saveMemory(key, synced());
  forgetMissingProjects(ana, ["prj_1", "prj_3"]);
  forgetProjectNotes(revoked);
  for (const key of [removed, revoked]) {
    expect(loadMemory(key)).toMatchObject({ notes: {}, cursor: null, outbox: [{ opId: "op" }] });
  }
  expect(loadMemory(kept).notes.n1).toEqual(note);
  expect(loadMemory(bo).notes.n1).toEqual(note);
});

it("reads a value of another shape as a fresh copy", () => {
  const key = memoryKey(ana, "prj_1")!;
  disk.set(key, JSON.stringify({ v: 2 }));
  expect(loadMemory(key)).toEqual(emptyMemoryState());
  disk.set(key, "{not json");
  expect(loadMemory(key)).toEqual(emptyMemoryState());
});
