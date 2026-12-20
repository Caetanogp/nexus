import type { MemoryAnswer, MemoryPull, MemoryReset, ProjectMemoryClient, WireMemoryState } from "@nexus/kit";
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

const { clearProjectScope, endMemorySession, keepChange, memoryTicket, startSync, watchProjectCleared } = await import("./project-memory-scope");
const { loadMemory, loadProjects, memoryKey, saveMemory } = await import("./project-memory-store");
const { memoryOffered, readProjects, recheckAvailability, recordAvailability, watchAvailability } = await import("./project-memory-projects");
const { applyReset, emptyMemoryState, enqueueCreate } = await import("@nexus/kit");
const { MEMORY_POLL_MS, wakeSync } = await import("./project-memory-wake");

const ACME = { gateway: "https://api.nexus.inc", user: "usr_ana", tenant: "ten_acme" };
const KEY = memoryKey(ACME, "prj_1")!;
const OTHER_ORG = memoryKey({ ...ACME, tenant: "ten_beta" }, "prj_1")!;
const NOW = Date.parse("2026-12-19T12:00:00.000Z");
const ready = () => applyReset(emptyMemoryState(), RESET.ok ? RESET.value : (undefined as never), NOW);
const draft = { title: "Mine", body: "my words", tags: [] };
const create = (s: ReturnType<typeof emptyMemoryState>) => enqueueCreate(s, { opId: "o1", noteId: "n1" }, draft, NOW);
const STATE: MemoryAnswer<WireMemoryState> = { ok: true, value: { enabled: true, memberWrite: false, generation: 1, version: 1, access: { read: true, write: true, admin: false } } };
const RESET: MemoryAnswer<MemoryReset> = {
  ok: true,
  value: { generation: 1, canWrite: true, notes: [{ id: "a", revision: 1, title: "a", body: "secret", tags: [], updatedAt: "2026-12-19T12:00:00.000Z" }], cursor: "s1", changes: [], changesCursor: "s2" },
};

/** A client whose answers wait until `release`: a slow network, for a reply that lands after the scope ended. */
function slowClient() {
  const calls: string[] = [];
  let release!: () => void;
  const gate = new Promise<void>((resolve) => (release = resolve));
  const client = {
    state: async () => (calls.push("state"), await gate, STATE),
    reset: async () => (calls.push("reset"), RESET),
    pull: async () => {
      throw new Error("not used");
    },
    send: async () => {
      throw new Error("not used");
    },
  } as unknown as ProjectMemoryClient;
  return { client, calls, release };
}

describe("project memory scope", () => {
  beforeEach(() => disk.clear());

  it("keeps nothing from a reply that lands after sign-out", async () => {
    const { client, release } = slowClient();
    const shown = vi.fn();
    const sync = startSync(KEY, "prj_1", client, shown);
    endMemorySession();
    release();
    expect(await sync).toBe("ended");
    expect(disk.has(KEY)).toBe(false);
    expect(shown).not.toHaveBeenCalled();
  });

  it("starts no queued sync after sign-out", async () => {
    const first = slowClient();
    const second = slowClient();
    const running = startSync(KEY, "prj_1", first.client, () => undefined);
    const queued = startSync(KEY, "prj_1", second.client, () => undefined);
    endMemorySession();
    first.release();
    second.release();
    expect(await running).toBe("ended");
    expect(await queued).toBe("ended");
    expect(second.calls).toEqual([]);
  });

  it("keeps nothing from a sync of a project that left the list meanwhile", async () => {
    const { client, release } = slowClient();
    const sync = startSync(KEY, "prj_1", client, () => undefined);
    clearProjectScope(KEY);
    release();
    expect(await sync).toBe("ended");
    expect(disk.has(KEY)).toBe(false);
    // A sync asked for after the clear works again.
    const next = slowClient();
    next.release();
    expect(await startSync(KEY, "prj_1", next.client, () => undefined)).toBe("synced");
    expect(disk.get(KEY)).toContain("secret");
  });

  it("keeps and shows nothing from a project list that lands after sign-out", async () => {
    // A copy of a project the late list leaves out: the late list must not forget it.
    const kept = memoryKey(ACME, "prj_gone")!;
    saveMemory(kept, ready());
    let answer!: (value: unknown) => void;
    const read = readProjects(() => new Promise((resolve) => (answer = resolve)), ACME);
    endMemorySession();
    answer({ data: [{ id: "prj_1", name: "One" }] });
    expect(await read).toEqual({ kind: "ended" });
    expect(loadProjects(ACME)).toBeUndefined();
    expect(Object.keys(loadMemory(kept).notes)).toEqual(["a"]);
    // A list read in the scope that holds is kept, and forgets the copies of projects missing from it.
    expect(await readProjects(async () => ({ data: [{ id: "prj_1", name: "One" }] }), ACME)).toEqual({ kind: "list", projects: [{ id: "prj_1", name: "One" }] });
    expect(loadProjects(ACME)).toEqual([{ id: "prj_1", name: "One" }]);
    expect(loadMemory(kept).notes).toEqual({});
  });

  it("tells an open view at once when its project leaves the list, and its sheets' tickets end", async () => {
    const open = memoryKey(ACME, "prj_gone")!;
    saveMemory(open, ready());
    const sheet = memoryTicket(open);
    const heard = vi.fn(() => expect(sheet.live()).toBe(false));
    const stop = watchProjectCleared(open, heard);
    const other = vi.fn();
    const stopOther = watchProjectCleared(KEY, other);
    await readProjects(async () => ({ data: [{ id: "prj_1", name: "One" }] }), ACME);
    expect(heard).toHaveBeenCalledTimes(1);
    expect(other).not.toHaveBeenCalled();
    expect(loadMemory(open).notes).toEqual({});
    stop();
    stopOther();
  });

  it("hides each project's Memory entry after a 404 or 405 from the memory routes, keeps the copies, and shows it again when they answer", async () => {
    saveMemory(KEY, ready());
    const list = [{ id: "prj_1", name: "One" }];
    const answering = (answer: MemoryAnswer<WireMemoryState>) => ({ state: async () => answer }) as unknown as ProjectMemoryClient;
    expect(memoryOffered(ACME)).toBe(true);
    recordAvailability(ACME, "off");
    expect(memoryOffered(ACME)).toBe(false);
    expect(Object.keys(loadMemory(KEY).notes)).toEqual(["a"]);
    // A failed or unanswered sync says nothing either way.
    recordAvailability(ACME, "retry");
    expect(memoryOffered(ACME)).toBe(false);
    // While hidden, a list read asks one project's state: still a 404 or 405, or no answer, keeps them hidden.
    expect(await recheckAvailability(ACME, list, answering({ ok: false, scope: "off" }))).toBe(false);
    expect(await recheckAvailability(ACME, list, answering({ ok: false, scope: "retry" }))).toBe(false);
    expect(await recheckAvailability(ACME, list, answering(STATE))).toBe(true);
    recordAvailability(ACME, "off");
    recordAvailability(ACME, "paused");
    expect(memoryOffered(ACME)).toBe(true);
  });

  it("tells a list still mounted behind Memory at once when a 404 or 405 hides the entries, and when they show again", () => {
    // The person opened Memory from Projects; the list stays mounted and listens.
    let offered = memoryOffered(ACME);
    const stop = watchAvailability(() => (offered = memoryOffered(ACME)));
    try {
      // The Memory page's sync meets a 404 or 405, then the person goes back.
      recordAvailability(ACME, "off");
      expect(offered).toBe(false);
      recordAvailability(ACME, "synced");
      expect(offered).toBe(true);
    } finally {
      stop();
    }
  });

  it("removes a note deleted elsewhere from an open view within a minute, and pulls only in the foreground", async () => {
    vi.useFakeTimers();
    try {
      saveMemory(KEY, ready());
      const pulls: MemoryAnswer<MemoryPull>[] = [
        { ok: true, value: { events: [], cursor: "s3", generation: 1 } },
        // Desktop deleted note "a" after the view opened.
        { ok: true, value: { events: [{ kind: "delete", id: "a", revision: 2 }], cursor: "s4", generation: 1 } },
      ];
      const asked: string[] = [];
      const client = {
        state: async () => (asked.push("state"), STATE),
        pull: async () => (asked.push("pull"), pulls.shift()!),
        reset: async () => RESET,
        send: async () => ({ kind: "scope", scope: "retry" }),
      } as unknown as ProjectMemoryClient;
      const shown: string[][] = [];
      let active = true;
      const stop = wakeSync(() => void startSync(KEY, "prj_1", client, (s) => shown.push(Object.keys(s.notes))), { onForeground: () => () => undefined, onNetwork: () => () => undefined, active: () => active });
      await vi.advanceTimersByTimeAsync(0);
      expect(asked).toEqual(["state", "pull"]);
      expect(Object.keys(loadMemory(KEY).notes)).toEqual(["a"]);
      await vi.advanceTimersByTimeAsync(MEMORY_POLL_MS);
      expect(Object.keys(loadMemory(KEY).notes)).toEqual([]);
      expect(shown.at(-1)).toEqual([]);
      // In the background, the timer pulls nothing.
      active = false;
      await vi.advanceTimersByTimeAsync(MEMORY_POLL_MS * 3);
      expect(asked).toEqual(["state", "pull", "state", "pull"]);
      stop();
    } finally {
      vi.useRealTimers();
    }
  });

  it("does not save a draft opened before an organization switch into the new organization", () => {
    saveMemory(KEY, ready());
    saveMemory(OTHER_ORG, ready());
    const opened = memoryTicket(KEY);
    // The switch ends the session (`switchOrg` in auth.tsx), and the view now shows the new organization's copy.
    endMemorySession();
    expect(keepChange(opened, OTHER_ORG, "synced", create)).toBe("refused");
    expect(keepChange(opened, KEY, "synced", create)).toBe("refused");
    expect(loadMemory(OTHER_ORG).outbox).toEqual([]);
    expect(loadMemory(KEY).outbox).toEqual([]);
    // A sheet opened in the new scope saves there.
    expect(keepChange(memoryTicket(OTHER_ORG), OTHER_ORG, "synced", create)).toBe("queued");
    expect(loadMemory(OTHER_ORG).outbox).toMatchObject([{ opId: "o1" }]);
  });

  it("queues a write only while memory takes writes now, and still keeps words in review", () => {
    saveMemory(KEY, ready());
    const ticket = memoryTicket(KEY);
    // Memory paused (or turned off) while the editor was open: the save keeps nothing, so the editor keeps the words.
    expect(keepChange(ticket, KEY, "paused", create)).toBe("refused");
    expect(keepChange(ticket, KEY, "off", create)).toBe("refused");
    expect(loadMemory(KEY).outbox).toEqual([]);
    // Words that only go to review need no write access.
    const toReview = (s: ReturnType<typeof emptyMemoryState>) => ({ ...s, conflicts: [...s.conflicts, { id: "c1", noteId: "a", reason: "forbidden" as const, draft, at: NOW }] });
    expect(keepChange(ticket, KEY, "paused", toReview)).toBe("review");
    expect(loadMemory(KEY).conflicts).toMatchObject([{ id: "c1" }]);
  });
});
