import { describe, expect, it } from "vitest";
import { createCoreClient } from "./core-client";
import { createProjectMemoryClient } from "./project-memory-client";
import type { MemoryOp } from "./project-memory-sync";

type Reply = { status: number; body?: unknown; text?: string };
type Seen = { method: string; path: string; headers: Headers; body: unknown };

/** A Gateway that answers each `METHOD path` (query included) with the next reply listed for it. */
function gateway(routes: Record<string, Reply[]>) {
  const seen: Seen[] = [];
  const core = createCoreClient({
    baseUrl: "https://gateway.test",
    apiKey: "k",
    ifMatch: true,
    fetch: async (input, init) => {
      const url = new URL(String(input));
      const key = `${init?.method ?? "GET"} ${url.pathname}${url.search}`;
      seen.push({ method: init?.method ?? "GET", path: `${url.pathname}${url.search}`, headers: new Headers(init?.headers), body: init?.body ? JSON.parse(String(init.body)) : undefined });
      const reply = routes[key]?.shift();
      if (!reply) throw new Error(`unexpected ${key}`);
      return new Response(reply.text ?? (reply.body === undefined ? null : JSON.stringify(reply.body)), { status: reply.status });
    },
  });
  return { memory: createProjectMemoryClient(core.exchange), seen };
}

const P = "/v1/projects/prj_1/memory";
const wire = (id: string, revision: number, body = `body of ${id}`) => ({ id, projectId: "prj_1", revision, title: id, body, tags: [], updatedAt: "2026-12-19T12:00:00.000Z", updatedBy: { kind: "human" } });
const err = (status: number, code: string, details?: Record<string, unknown>): Reply => ({ status, body: { error: { type: "x", code, message: "m", ...(details ? { details } : {}) } } });
const OFF_404: Reply = { status: 404, body: { error: { type: "not_found", code: "not_found", message: "no such endpoint" } } };
const OFF_405: Reply = { status: 405, body: { error: { type: "invalid_request_error", code: "method_not_allowed", message: "GET is not allowed" } } };
const common = { generation: 2, createdAt: 0, attempted: true };
const create: MemoryOp = { kind: "create", opId: "op-c", noteId: "n1", title: "", body: "First line\nmore", tags: [], ...common };
const edit: MemoryOp = { kind: "edit", opId: "op-e", noteId: "n1", base: 3, title: "T", body: "B", tags: ["x"], ...common };
const del: MemoryOp = { kind: "delete", opId: "op-d", noteId: "n1", base: 3, ...common };

describe("project memory writes", () => {
  it("sends the op's key, generation and base, and the derived title", async () => {
    const { memory, seen } = gateway({ [`POST ${P}/notes`]: [{ status: 201, body: wire("n1", 1) }], [`PUT ${P}/notes/n1`]: [{ status: 200, body: wire("n1", 4) }] });
    expect(await memory.send("prj_1", create)).toMatchObject({ kind: "settle", outcome: { kind: "saved", note: { id: "n1", revision: 1, source: "human" } } });
    expect(await memory.send("prj_1", edit)).toMatchObject({ kind: "settle", outcome: { kind: "saved", note: { revision: 4 } } });
    expect(seen.map((s) => [s.headers.get("idempotency-key"), s.headers.get("nexus-memory-generation"), s.headers.get("if-match")])).toEqual([["op-c", "2", null], ["op-e", "2", '"3"']]);
    expect(seen[0]?.body).toEqual({ id: "n1", title: "First line", body: "First line\nmore", tags: [] });
  });

  it("reads a replay that carries only the revision as landed, or deleted for a delete", async () => {
    const replay = (deleted: boolean): Reply => ({ status: 200, body: { id: "n1", projectId: "prj_1", revision: 4, deleted, replayed: true } });
    const { memory } = gateway({ [`PUT ${P}/notes/n1`]: [replay(false)], [`DELETE ${P}/notes/n1`]: [replay(true)] });
    expect(await memory.send("prj_1", edit)).toEqual({ kind: "settle", outcome: { kind: "landed", revision: 4 } });
    expect(await memory.send("prj_1", del)).toEqual({ kind: "settle", outcome: { kind: "deleted", revision: 4 } });
  });

  it("reads a taken create ID as landed, or as deleted when it was deleted since", async () => {
    const { memory } = gateway({ [`POST ${P}/notes`]: [err(409, "note_exists", { revision: 2, deleted: false }), err(409, "note_exists", { revision: 3, deleted: true })] });
    expect(await memory.send("prj_1", create)).toEqual({ kind: "settle", outcome: { kind: "landed", revision: 2 } });
    expect(await memory.send("prj_1", create)).toEqual({ kind: "settle", outcome: { kind: "refused", reason: "deleted", deletedAt: 3 } });
  });

  it("voids the generation and asks for a pull on a generation refusal, with or without the header", async () => {
    const { memory } = gateway({ [`PUT ${P}/notes/n1`]: [err(409, "memory_generation_changed", { generation: 3 }), err(428, "memory_generation_required")] });
    for (let i = 0; i < 2; i++) expect(await memory.send("prj_1", edit)).toEqual({ kind: "settle", outcome: { kind: "refused", reason: "purged" }, pull: true });
  });

  it("tells a refused write from a memory that is off, forbidden, paused or not answering", async () => {
    const { memory } = gateway({
      [`PUT ${P}/notes/n1`]: [err(409, "note_deleted", { revision: 5 }), err(403, "memory_write_forbidden"), err(403, "memory_read_forbidden"), err(409, "project_memory_off"), OFF_404, { status: 502, text: "<html>bad gateway</html>" }, err(400, "memory_invalid")],
    });
    const results = [];
    for (let i = 0; i < 7; i++) results.push(await memory.send("prj_1", edit));
    expect(results).toEqual([
      { kind: "settle", outcome: { kind: "refused", reason: "deleted", deletedAt: 5 } },
      { kind: "settle", outcome: { kind: "refused", reason: "forbidden" } },
      { kind: "scope", scope: "forget" },
      { kind: "scope", scope: "paused" },
      { kind: "scope", scope: "off" },
      { kind: "scope", scope: "retry" },
      { kind: "settle", outcome: { kind: "refused", reason: "invalid" } },
    ]);
  });
});

describe("the read after a version mismatch", () => {
  it("gives the current note to review, and only note_not_found means deleted", async () => {
    const mismatch = err(412, "version_mismatch", { etag: '"5"', revision: 5 });
    const { memory } = gateway({
      [`PUT ${P}/notes/n1`]: Array.from({ length: 6 }, () => mismatch),
      [`GET ${P}/notes/n1`]: [{ status: 200, body: wire("n1", 5, "theirs") }, err(404, "note_not_found"), err(404, "project_not_found"), OFF_404, OFF_405, { status: 404 }],
      [`GET ${P}`]: [{ status: 200, body: { enabled: true, memberWrite: false, generation: 2, version: 1, access: { read: true, write: true, admin: false } } }],
    });
    const results = [];
    for (let i = 0; i < 6; i++) results.push(await memory.send("prj_1", edit));
    expect(results).toEqual([
      { kind: "settle", outcome: { kind: "refused", reason: "changed", current: expect.objectContaining({ revision: 5, body: "theirs" }) } },
      { kind: "settle", outcome: { kind: "refused", reason: "deleted" } },
      { kind: "scope", scope: "forget" },
      // The flag went off between the 412 and the read.
      { kind: "scope", scope: "off" },
      { kind: "scope", scope: "off" },
      // An empty 404 is not Gateway's memory answer: try again, keep the op.
      { kind: "scope", scope: "retry" },
    ]);
  });
});

describe("answers the copy cannot keep", () => {
  it("never installs a note read after a 412 across a purge", async () => {
    const { memory } = gateway({
      [`PUT ${P}/notes/n1`]: [err(412, "version_mismatch", { revision: 1 })],
      [`GET ${P}/notes/n1`]: [{ status: 200, body: wire("n1", 1, "a new generation's note") }],
      [`GET ${P}`]: [{ status: 200, body: { enabled: true, memberWrite: false, generation: 3, version: 4, access: { read: true, write: true, admin: false } } }],
    });
    expect(await memory.send("prj_1", edit)).toEqual({ kind: "settle", outcome: { kind: "refused", reason: "purged" }, pull: true });
  });

  it("reads a malformed page, note or state as no answer", async () => {
    const { memory } = gateway({
      [`GET ${P}/changes?cursor=c&limit=200`]: [
        { status: 200, body: { changes: [], generation: 2, hasMore: false } },
        { status: 200, body: { changes: [{ op: "upsert", note: { id: "n1" } }], generation: 2, cursor: "d", hasMore: false } },
        { status: 200, body: { changes: [], generation: 2, cursor: "d" } },
      ],
      [`GET ${P}`]: [{ status: 200, body: { enabled: true, generation: "2" } }],
      [`POST ${P}/notes`]: [{ status: 201, body: { id: "n1" } }],
      // A replay whose revision is not a whole number.
      [`PUT ${P}/notes/n1`]: [{ status: 200, body: { id: "n1", projectId: "prj_1", revision: 2.5, deleted: false, replayed: true } }],
    });
    for (let i = 0; i < 3; i++) expect(await memory.pull("prj_1", "c")).toEqual({ ok: false, scope: "retry" });
    expect(await memory.send("prj_1", edit)).toEqual({ kind: "scope", scope: "retry" });
    expect(await memory.state("prj_1")).toEqual({ ok: false, scope: "retry" });
    expect(await memory.send("prj_1", create)).toEqual({ kind: "scope", scope: "retry" });
  });
});

describe("a snapshot the copy cannot install", () => {
  const ready: Reply = { status: 200, body: { enabled: true, memberWrite: false, generation: 2, version: 1, access: { read: true, write: true, admin: false } } };
  it("refuses a page with no explicit end, and pages that name different heads", async () => {
    const { memory } = gateway({
      [`GET ${P}`]: [ready, ready],
      [`GET ${P}/snapshot?limit=200`]: [
        { status: 200, body: { notes: [wire("a", 1)], generation: 2, cursor: "H" } },
        { status: 200, body: { notes: [wire("a", 1)], generation: 2, cursor: "H", nextPageToken: "p2" } },
      ],
      [`GET ${P}/snapshot?limit=200&pageToken=p2`]: [{ status: 200, body: { notes: [wire("b", 1)], generation: 2, cursor: "H2", nextPageToken: null } }],
    });
    expect(await memory.reset("prj_1")).toEqual({ ok: false, scope: "retry", generation: 2 });
    expect(await memory.reset("prj_1")).toEqual({ ok: false, scope: "retry", generation: 2 });
  });
});

describe("a write receipt the copy cannot settle", () => {
  it("settles nothing on a receipt that is incomplete or names another note, project or revision", async () => {
    const tombstone = { id: "n1", projectId: "prj_1", revision: 4, deletedAt: "2026-12-19T12:00:00.000Z", deletedBy: { kind: "human", userId: "usr_1" } };
    const replay = { id: "n1", projectId: "prj_1", revision: 4, deleted: true, replayed: true };
    const bad: Reply[] = [
      { status: 200, body: { revision: 4 } },
      { status: 200, body: { ...tombstone, deletedAt: undefined } },
      { status: 200, body: { ...tombstone, deletedAt: "x" } },
      { status: 200, body: { ...tombstone, deletedBy: undefined } },
      { status: 200, body: { ...tombstone, deletedBy: { kind: "robot" } } },
      { status: 200, body: { ...tombstone, id: "n2" } },
      { status: 200, body: { ...tombstone, projectId: "prj_2" } },
      { status: 200, body: { ...tombstone, revision: 3 } },
      { status: 200, body: { ...replay, deleted: undefined } },
      { status: 200, body: { ...replay, deleted: false } },
      { status: 200, body: { ...replay, projectId: "prj_2" } },
    ];
    const { memory } = gateway({
      [`DELETE ${P}/notes/n1`]: [...bad, { status: 200, body: tombstone }],
      // Another note's replay, and an edit replayed as deleted (Gateway answers that with 409 note_deleted instead).
      [`PUT ${P}/notes/n1`]: [{ status: 200, body: { ...replay, id: "n9", deleted: false } }, { status: 200, body: replay }],
    });
    for (let i = 0; i < bad.length; i++) expect(await memory.send("prj_1", del)).toEqual({ kind: "scope", scope: "retry" });
    expect(await memory.send("prj_1", del)).toEqual({ kind: "settle", outcome: { kind: "deleted", revision: 4 } });
    for (let i = 0; i < 2; i++) expect(await memory.send("prj_1", edit)).toEqual({ kind: "scope", scope: "retry" });
  });
});

describe("project memory reads", () => {
  const state = (generation: number, write = true): Reply => ({ status: 200, body: { enabled: true, memberWrite: false, generation, version: 1, access: { read: true, write, admin: false } } });

  it("reads every snapshot page and the catch-up into one reset", async () => {
    const { memory } = gateway({
      [`GET ${P}`]: [state(2, false)],
      [`GET ${P}/snapshot?limit=200`]: [{ status: 200, body: { notes: [wire("a", 1)], generation: 2, cursor: "H", nextPageToken: "p2" } }],
      [`GET ${P}/snapshot?limit=200&pageToken=p2`]: [{ status: 200, body: { notes: [wire("b", 1)], generation: 2, cursor: "H", nextPageToken: null } }],
      [`GET ${P}/changes?cursor=H&limit=200`]: [{ status: 200, body: { changes: [{ op: "upsert", note: wire("c", 2) }], generation: 2, cursor: "c1", hasMore: true } }],
      [`GET ${P}/changes?cursor=c1&limit=200`]: [{ status: 200, body: { changes: [{ op: "delete", tombstone: { id: "a", projectId: "prj_1", revision: 2 } }], generation: 2, cursor: "c2", hasMore: false } }],
    });
    const answer = await memory.reset("prj_1");
    expect(answer).toMatchObject({ ok: true, value: { generation: 2, canWrite: false, cursor: "H", changesCursor: "c2" } });
    if (!answer.ok) return;
    expect(answer.value.notes.map((n) => n.id)).toEqual(["a", "b"]);
    expect(answer.value.changes).toEqual([{ kind: "upsert", note: expect.objectContaining({ id: "c" }) }, { kind: "delete", id: "a", revision: 2 }]);
  });

  it("starts no reset across a purge, and hides memory that is off", async () => {
    const { memory } = gateway({
      [`GET ${P}`]: [state(2), OFF_405],
      [`GET ${P}/snapshot?limit=200`]: [{ status: 200, body: { notes: [], generation: 3, cursor: "H", nextPageToken: null } }],
    });
    expect(await memory.reset("prj_1")).toEqual({ ok: false, scope: "retry", generation: 2 });
    expect(await memory.reset("prj_1")).toEqual({ ok: false, scope: "off" });
  });

  it("names the generation its state read saw when memory is paused, so a purge is forgotten at once", async () => {
    const off = (generation: number): Reply => ({ status: 200, body: { enabled: false, memberWrite: false, generation, version: 1, access: { read: true, write: true, admin: false } } });
    const { memory } = gateway({ [`GET ${P}`]: [off(3)] });
    expect(await memory.reset("prj_1")).toEqual({ ok: false, scope: "paused", generation: 3 });
  });

  it("names the generation its state read saw before it asks for any snapshot page", async () => {
    const { memory, seen } = gateway({
      [`GET ${P}`]: [state(3)],
      [`GET ${P}/snapshot?limit=200`]: [{ status: 200, body: { notes: [], generation: 3, cursor: "H", nextPageToken: null } }],
      [`GET ${P}/changes?cursor=H&limit=200`]: [{ status: 200, body: { changes: [], generation: 3, cursor: "H", hasMore: false } }],
    });
    const heard: [number, number][] = [];
    await memory.reset("prj_1", undefined, (generation) => heard.push([generation, seen.length]));
    // Heard after the state read alone: a stalled snapshot cannot hold back the forgetting of a purge.
    expect(heard).toEqual([[3, 1]]);
  });

  it("asks for a reset when the cursor expired or the generation moved between pages, and names a purge", async () => {
    const { memory } = gateway({
      [`GET ${P}/changes?cursor=old&limit=200`]: [err(410, "memory_reset_required", { reason: "expired" })],
      [`GET ${P}/changes?cursor=gone&limit=200`]: [err(410, "memory_reset_required", { reason: "purged" })],
      [`GET ${P}/changes?cursor=c&limit=200`]: [{ status: 200, body: { changes: [], generation: 2, cursor: "d", hasMore: true } }],
      [`GET ${P}/changes?cursor=d&limit=200`]: [{ status: 200, body: { changes: [], generation: 3, cursor: "e", hasMore: false } }],
    });
    expect(await memory.pull("prj_1", "old")).toEqual({ ok: false, scope: "reset" });
    expect(await memory.pull("prj_1", "gone")).toEqual({ ok: false, scope: "purged" });
    expect(await memory.pull("prj_1", "c")).toEqual({ ok: false, scope: "reset" });
  });
});
