import {
  emptyMemoryState,
  enqueueCreate,
  enqueueEdit,
  visibleNotes,
  type MemoryAnswer,
  type MemoryPull,
  type MemoryReset,
  type MemorySendResult,
  type ProjectMemoryClient,
  type ProjectMemoryState,
  type ProjectNote,
  type WireMemoryState,
  type AgentClient,
} from "@nexus/kit";
import { beforeEach, describe, expect, it, vi } from "vitest";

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

const { syncProject, runSerial } = await import("./project-memory-sync-task");
const { startSync } = await import("./project-memory-scope");
const { loadMemory, memoryKey, saveMemory } = await import("./project-memory-store");
const { projectMemoryOn } = await import("./project-memory-flag");

const NOW = Date.parse("2026-12-19T12:00:00.000Z");
const note = (id: string, revision: number, body = `body of ${id}`): ProjectNote => ({ id, revision, title: id, body, tags: [], updatedAt: "2026-12-19T12:00:00.000Z" });
const memoryState = (generation = 1, write = true): MemoryAnswer<WireMemoryState> => ({ ok: true, value: { enabled: true, memberWrite: false, generation, version: 1, access: { read: true, write, admin: false } } });
const resetOf = (notes: ProjectNote[], generation = 1, canWrite = true): MemoryAnswer<MemoryReset> => ({ ok: true, value: { generation, canWrite, notes, cursor: "s1", changes: [], changesCursor: "s2" } });

/** A client that answers from scripted queues, and records what it was asked. */
function fakeClient(script: { state?: MemoryAnswer<WireMemoryState>[]; reset?: MemoryAnswer<MemoryReset>[]; pull?: MemoryAnswer<MemoryPull>[]; send?: MemorySendResult[] }) {
  const calls: string[] = [];
  const next = <T,>(queue: T[] | undefined, name: string): T => {
    calls.push(name);
    const answer = queue?.shift();
    if (!answer) throw new Error(`no scripted ${name}`);
    return answer;
  };
  const client: ProjectMemoryClient = {
    state: async () => next(script.state, "state"),
    // Like the kit client: the generation its state read saw is heard before any snapshot page.
    reset: async (_project, _signal, onGeneration) => {
      const answer = next(script.reset, "reset");
      const generation = answer.ok ? answer.value.generation : answer.generation;
      if (generation !== undefined) onGeneration?.(generation);
      return answer;
    },
    pull: async () => next(script.pull, "pull"),
    send: async (_project, op) => next(script.send, `send:${op.opId}`),
  };
  return { client, calls };
}

function io(client: ProjectMemoryClient, start: ProjectMemoryState) {
  let state = start;
  let epoch = 0;
  return {
    get state() {
      return state;
    },
    io: { api: client, projectId: "prj_1", load: () => state, save: (s: ProjectMemoryState) => void (state = s), epoch: () => epoch, bumpEpoch: () => void epoch++, now: () => NOW },
  };
}

const synced = (notes: ProjectNote[]): ProjectMemoryState => ({ ...emptyMemoryState(), generation: 1, cursor: "c1", syncedAt: NOW, notes: Object.fromEntries(notes.map((n) => [n.id, n])) });

describe("a project's sync", () => {
  it("starts from a snapshot, then sends what waits", async () => {
    const { client, calls } = fakeClient({ state: [memoryState()], reset: [resetOf([note("a", 1)])], send: [{ kind: "settle", outcome: { kind: "saved", note: note("c", 1, "mine") } }] });
    const run = io(client, { ...emptyMemoryState(), generation: 1 });
    run.io.save(enqueueCreate(run.state, { opId: "op1", noteId: "c" }, { title: "", body: "mine", tags: [] }, NOW));
    expect(await syncProject(run.io)).toBe("synced");
    expect(calls).toEqual(["state", "reset", "send:op1"]);
    expect(visibleNotes(run.state).map((row) => [row.id, row.pending])).toEqual([["a", false], ["c", false]]);
  });

  it("pulls the changes when the copy is current, and drains nothing when nothing waits", async () => {
    const { client, calls } = fakeClient({ state: [memoryState()], pull: [{ ok: true, value: { events: [{ kind: "delete", id: "a", revision: 2 }], cursor: "c2", generation: 1 } }] });
    const run = io(client, synced([note("a", 1)]));
    expect(await syncProject(run.io)).toBe("synced");
    expect(calls).toEqual(["state", "pull"]);
    expect(run.state.cursor).toBe("c2");
    expect(run.state.gone).toEqual({ a: 2 });
  });

  it("resets before it sends more when a write is refused for a new generation", async () => {
    const { client, calls } = fakeClient({
      state: [memoryState(1), memoryState(2)],
      pull: [{ ok: true, value: { events: [], cursor: "c2", generation: 1 } }],
      reset: [resetOf([note("x", 1)], 2)],
      send: [{ kind: "settle", outcome: { kind: "refused", reason: "purged" }, pull: true }],
    });
    const run = io(client, enqueueEdit(synced([note("a", 1)]), { opId: "e", noteId: "a" }, { title: "", body: "mine", tags: [] }, { revision: 1, generation: 1 }, NOW));
    expect(await syncProject(run.io)).toBe("synced");
    expect(calls).toEqual(["state", "pull", "send:e", "state", "reset"]);
    expect(run.state.generation).toBe(2);
    expect(run.state.conflicts).toMatchObject([{ noteId: "a", reason: "purged" }]);
    expect(visibleNotes(run.state).map((row) => row.id)).toEqual(["x"]);
  });

  it("forgets the notes and holds the outbox when access is lost, and keeps everything when memory is off", async () => {
    const start = enqueueEdit(synced([note("a", 1)]), { opId: "e", noteId: "a" }, { title: "", body: "mine", tags: [] }, { revision: 1, generation: 1 }, NOW);
    const lost = io(fakeClient({ state: [{ ok: false, scope: "forget" }] }).client, start);
    expect(await syncProject(lost.io)).toBe("forgotten");
    expect(lost.state.notes).toEqual({});
    expect(lost.state.outbox).toHaveLength(1);
    expect(lost.io.epoch()).toBe(1);
    const off = io(fakeClient({ state: [{ ok: false, scope: "off" }] }).client, start);
    expect(await syncProject(off.io)).toBe("off");
    expect(off.state).toBe(start);
  });

  it("forgets a purged memory's notes at once, keeps the waiting change for review, and stays forgotten when the reset fails", async () => {
    const { client, calls } = fakeClient({
      state: [memoryState(1), memoryState(2)],
      pull: [{ ok: false, scope: "purged" }],
      reset: [{ ok: false, scope: "retry" }],
    });
    const run = io(client, enqueueEdit(synced([note("a", 1)]), { opId: "e", noteId: "a" }, { title: "", body: "mine", tags: [] }, { revision: 1, generation: 1 }, NOW));
    expect(await syncProject(run.io)).toBe("retry");
    expect(calls).toEqual(["state", "pull", "state", "reset"]);
    expect(run.state.notes).toEqual({});
    expect(run.state.outbox).toEqual([]);
    expect(run.state.conflicts).toMatchObject([{ noteId: "a", reason: "purged", draft: { body: "mine" } }]);
    expect(visibleNotes(run.state)).toEqual([]);
  });

  it("forgets a purged memory's notes even while memory is off", async () => {
    const off: MemoryAnswer<WireMemoryState> = { ok: true, value: { enabled: false, memberWrite: false, generation: 2, version: 3, access: { read: true, write: true, admin: false } } };
    const { client, calls } = fakeClient({ state: [off] });
    const start = enqueueEdit(synced([note("a", 1, "secret")]), { opId: "e", noteId: "a" }, { title: "a", body: "mine", tags: [] }, { revision: 1, generation: 1 }, NOW);
    const run = io(client, start);
    expect(await syncProject(run.io)).toBe("paused");
    expect(calls).toEqual(["state"]);
    expect(JSON.stringify(run.state)).not.toContain("secret");
    expect(run.state.conflicts).toMatchObject([{ noteId: "a", reason: "purged", draft: { body: "mine" } }]);
  });

  it("forgets a purge the reset's own state read sees, before it says paused", async () => {
    // The copy needs a reset (write access changed); between the sync's state read and the reset's, the memory was
    // purged and switched off.
    const { client, calls } = fakeClient({ state: [memoryState(1, false)], reset: [{ ok: false, scope: "paused", generation: 2 }] });
    const start = enqueueEdit(synced([note("a", 1, "secret")]), { opId: "e", noteId: "a" }, { title: "a", body: "mine", tags: [] }, { revision: 1, generation: 1 }, NOW);
    const run = io(client, { ...start, canWrite: true });
    expect(await syncProject(run.io)).toBe("paused");
    expect(calls).toEqual(["state", "reset"]);
    expect(JSON.stringify(run.state)).not.toContain("secret");
    expect(run.state.conflicts).toMatchObject([{ noteId: "a", reason: "purged", draft: { body: "mine" } }]);
  });

  it("shows no purged text while the reset's snapshot is still on its way", async () => {
    let run: ReturnType<typeof io>;
    let whileWaiting = "";
    const client: ProjectMemoryClient = {
      state: async () => memoryState(1),
      reset: async (_project, _signal, onGeneration) => {
        // The reset's own state read sees generation 2 (purged and switched on again); its snapshot has not come yet.
        onGeneration?.(2);
        whileWaiting = JSON.stringify(run.state);
        return { ok: false, scope: "retry" };
      },
      pull: async () => ({ ok: false, scope: "retry" }),
      send: async () => ({ kind: "scope", scope: "retry" }),
    };
    run = io(client, { ...synced([note("a", 1, "secret")]), canWrite: false });
    expect(await syncProject(run.io)).toBe("retry");
    expect(whileWaiting).not.toBe("");
    expect(whileWaiting).not.toContain("secret");
  });

  it("drops a reset read while access was lost", async () => {
    let run: ReturnType<typeof io>;
    const client: ProjectMemoryClient = {
      state: async () => memoryState(),
      reset: async () => {
        run.io.bumpEpoch();
        return resetOf([note("leaked", 1)]);
      },
      pull: async () => ({ ok: false, scope: "retry" }),
      send: async () => ({ kind: "scope", scope: "retry" }),
    };
    run = io(client, emptyMemoryState());
    expect(await syncProject(run.io)).toBe("retry");
    expect(run.state.notes).toEqual({});
  });

  it("runs one sync at a time per account and project", async () => {
    const order: string[] = [];
    const slow = runSerial("k", async () => {
      await new Promise((resolve) => setTimeout(resolve, 5));
      order.push("first");
    });
    const fast = runSerial("k", async () => void order.push("second"));
    await Promise.all([slow, fast]);
    expect(order).toEqual(["first", "second"]);
  });
});

describe("the spec rows, on the phone's sync", () => {
  const words = (body: string) => ({ title: "Mine", body, tags: [] });
  const pulled = (cursor: string): MemoryAnswer<MemoryPull> => ({ ok: true, value: { events: [], cursor, generation: 1 } });

  it("Mobile edits offline while Desktop deletes: the note goes, and the words wait in review", async () => {
    const offline = enqueueEdit(synced([note("n", 3)]), { opId: "op1", noteId: "n" }, words("my words"), { revision: 3, generation: 1 }, NOW);
    const { client } = fakeClient({ state: [memoryState()], pull: [pulled("c2")], send: [{ kind: "settle", outcome: { kind: "refused", reason: "deleted", deletedAt: 4 } }] });
    const run = io(client, offline);
    expect(await syncProject(run.io)).toBe("synced");
    expect(run.state.notes.n).toBeUndefined();
    expect(visibleNotes(run.state)).toEqual([]);
    expect(run.state.conflicts).toMatchObject([{ noteId: "n", reason: "deleted", draft: { body: "my words" } }]);
  });

  it("a lost answer: the next sync sends the same op, and its replay lands once", async () => {
    const queued = enqueueEdit(synced([note("n", 3)]), { opId: "op1", noteId: "n" }, words("my words"), { revision: 3, generation: 1 }, NOW);
    const { client, calls } = fakeClient({
      state: [memoryState(), memoryState()],
      pull: [pulled("c2"), pulled("c3")],
      send: [{ kind: "scope", scope: "retry" }, { kind: "settle", outcome: { kind: "landed", revision: 4 } }],
    });
    const run = io(client, queued);
    expect(await syncProject(run.io)).toBe("retry");
    expect(run.state.outbox).toMatchObject([{ opId: "op1", attempted: true }]);
    expect(await syncProject(run.io)).toBe("synced");
    expect(calls.filter((call) => call.startsWith("send"))).toEqual(["send:op1", "send:op1"]);
    expect(run.state.outbox).toEqual([]);
    expect(visibleNotes(run.state)).toMatchObject([{ id: "n", body: "my words", revision: 4 }]);
  });

  it("a retention reset: an expired cursor installs the snapshot and its catch-up together", async () => {
    const catchUp: MemoryAnswer<MemoryReset> = { ok: true, value: { generation: 1, canWrite: true, notes: [note("kept", 5)], cursor: "s1", changes: [{ kind: "upsert", note: note("moved", 2) }], changesCursor: "s2" } };
    const { client, calls } = fakeClient({ state: [memoryState(), memoryState()], pull: [{ ok: false, scope: "reset" }], reset: [catchUp] });
    const run = io(client, synced([note("kept", 2), note("stale", 1)]));
    expect(await syncProject(run.io)).toBe("synced");
    expect(calls).toEqual(["state", "pull", "state", "reset"]);
    expect(Object.keys(run.state.notes).sort()).toEqual(["kept", "moved"]);
    expect(run.state.cursor).toBe("s2");
  });

  it("access revoked: the notes go from the phone, and the person's change is held", async () => {
    const waiting = enqueueEdit(synced([note("a", 1, "secret")]), { opId: "e", noteId: "a" }, words("mine"), { revision: 1, generation: 1 }, NOW);
    const { client } = fakeClient({ state: [memoryState()], pull: [{ ok: false, scope: "forget" }] });
    const run = io(client, waiting);
    expect(await syncProject(run.io)).toBe("forgotten");
    expect(run.state.notes).toEqual({});
    expect(JSON.stringify(run.state)).not.toContain("secret");
    expect(run.state.outbox).toMatchObject([{ opId: "e", body: "mine" }]);
    expect(visibleNotes(run.state)).toEqual([]);
  });
});

describe("upgrade", () => {
  beforeEach(() => disk.clear());

  it("An existing local or Assistant user upgrades", async () => {
    // What an existing install keeps: device preferences, screen caches (the Assistant's memory page reads the agent
    // API and keeps no notes on the phone), drafts.
    const before = new Map([
      ["pref:appearance", '"dark"'],
      ["cache:acme:assistant-settings", '{"name":"Nexus"}'],
      ["draft:acme:chat_1", '"half a message"'],
    ]);
    for (const [key, value] of before) disk.set(key, value);
    // The switch is on only for the exact value `on`: a build that sets nothing, or anything else, keeps it off.
    expect([undefined, "", "true", "1", "ON"].map(projectMemoryOn)).toEqual([false, false, false, false, false]);
    // Opening a project's copy for the first time reads a fresh one and writes nothing until there is something to keep.
    const key = memoryKey({ gateway: "https://api.nexus.inc", user: "usr_ana", tenant: "ten_acme" }, "prj_1")!;
    expect(loadMemory(key)).toEqual(emptyMemoryState());
    saveMemory(key, emptyMemoryState());
    expect(new Map(disk)).toEqual(before);
    // Turning project memory on uploads nothing: the first sync the view starts (`startSync`, as `useProjectMemory` does)
    // reads the project's notes, sends no write, and leaves every other key as it was.
    const { client, calls } = fakeClient({ state: [memoryState()], reset: [resetOf([note("shared", 1)])] });
    expect(await startSync(key, "prj_1", client, () => undefined)).toBe("synced");
    expect(calls).toEqual(["state", "reset"]);
    expect(loadMemory(key).outbox).toEqual([]);
    expect(Object.keys(loadMemory(key).notes)).toEqual(["shared"]);
    for (const [stored, value] of before) expect(disk.get(stored)).toBe(value);

    // An existing Assistant note reads through the Assistant memory page's own read path (`readMemory`, as `useMemory`
    // does), unchanged, with the project memory switch off and on. That read uploads nothing to project memory.
    const assistantNote = { id: "mem_1", text: "Ana prefers short answers", kind: "preference", createdAt: "2026-11-01T09:00:00.000Z" };
    const view = { notes: [assistantNote], savedModel: "auto", controls: true as const };
    for (const flag of [undefined, "on"]) {
      vi.stubEnv("EXPO_PUBLIC_NEXUS_PROJECT_MEMORY", flag as string);
      vi.resetModules();
      const flagModule = await import("./project-memory-flag");
      const { readMemory } = await import("./memory-read");
      expect(flagModule.PROJECT_MEMORY).toBe(flag === "on");
      const agent = { memory: vi.fn(async () => ({ kind: "view" as const, view: structuredClone(view) })), changeMemory: vi.fn() };
      expect(await readMemory(agent as unknown as AgentClient)).toEqual({ kind: "view", view });
      expect(agent.memory).toHaveBeenCalledTimes(1);
      expect(agent.changeMemory).not.toHaveBeenCalled();
      expect([...disk.keys()].filter((stored) => stored.startsWith("memory:") && stored !== key)).toEqual([]);
      expect(loadMemory(key).outbox).toEqual([]);
    }
    vi.unstubAllEnvs();
  });
});
