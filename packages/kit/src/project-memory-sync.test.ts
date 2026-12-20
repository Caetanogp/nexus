import { describe, expect, it } from "vitest";
import {
  applyGeneration,
  applyReset,
  conflictChoices,
  enqueueCreate,
  enqueueDelete,
  enqueueEdit,
  forgetPurged,
  markAttempted,
  nextOp,
  resolveConflict,
  settleOp,
} from "./project-memory-outbox";
import {
  applyChanges,
  emptyMemoryState,
  forgetNotes,
  MEMORY_OFFLINE_WINDOW_MS,
  needsSnapshot,
  noteTitle,
  searchNotes,
  visibleNotes,
  type MemorySeen,
  type ProjectMemoryState,
  type ProjectNote,
} from "./project-memory-sync";

const DAY = 24 * 60 * 60 * 1000;
const NOW = Date.parse("2026-12-19T12:00:00.000Z");
const note = (id: string, revision: number, body = `body of ${id}`): ProjectNote => ({ id, revision, title: id, body, tags: [], updatedAt: new Date(NOW - 1000 * (10 - revision)).toISOString() });
const start = (): ProjectMemoryState => ({ ...emptyMemoryState(), generation: 1 });
const withNotes = (...notes: ProjectNote[]): ProjectMemoryState => applyChanges(start(), notes.map((n) => ({ kind: "upsert", note: n })), "c1", NOW);
const draft = (body: string) => ({ title: "Mine", body, tags: [] });
const at = (revision: number, pendingOp?: string): MemorySeen => ({ revision, generation: 1, ...(pendingOp ? { pendingOp } : {}) });
const reset = (notes: ProjectNote[], extra: Partial<Parameters<typeof applyReset>[1]> = {}) => ({ generation: 1, canWrite: true, notes, cursor: "s1", changes: [], changesCursor: "s2", ...extra });

describe("feed", () => {
  it("applies a page twice with the same result, and never brings back a deleted note", () => {
    const page = [{ kind: "upsert" as const, note: note("a", 2) }, { kind: "delete" as const, id: "b", revision: 3 }];
    const once = applyChanges(withNotes(note("a", 1), note("b", 2)), page, "c2", NOW);
    expect(applyChanges(once, page, "c2", NOW)).toEqual(once);
    // An upsert of a deleted ID, older or newer, as a replayed or late answer carries it.
    const late = applyChanges(once, [{ kind: "upsert", note: note("b", 2) }, { kind: "upsert", note: note("b", 9) }], "c3", NOW);
    expect(late.notes.b).toBeUndefined();
    expect(late.cursor).toBe("c3");
    expect(visibleNotes(enqueueCreate(late, { opId: "c", noteId: "b" }, draft("words"), NOW)).map((row) => row.id)).toEqual(["a"]);
  });

  it("asks for a snapshot with no cursor, or after the offline window", () => {
    expect(needsSnapshot(emptyMemoryState(), NOW)).toBe(true);
    const synced = withNotes(note("a", 1));
    expect(needsSnapshot(synced, NOW + 29 * DAY)).toBe(false);
    expect(needsSnapshot(synced, NOW + MEMORY_OFFLINE_WINDOW_MS + 1)).toBe(true);
  });
});

describe("Mobile edits offline while Desktop deletes", () => {
  it("keeps the note deleted and the rejected draft for review, whatever arrives first", () => {
    const offline = enqueueEdit(withNotes(note("n", 3)), { opId: "op1", noteId: "n" }, draft("my words"), at(3), NOW);
    expect(nextOp(offline, NOW).op).toMatchObject({ kind: "edit", base: 3, generation: 1 });

    // The feed brings Desktop's delete first; the edit then gets 409 note_deleted.
    const fedFirst = applyChanges(offline, [{ kind: "delete", id: "n", revision: 4 }], "c2", NOW);
    const refused = settleOp(markAttempted(fedFirst, "op1"), "op1", { kind: "refused", reason: "deleted", deletedAt: 4 }, NOW);
    // The send arrives first; the feed brings the delete after.
    const sent = settleOp(markAttempted(offline, "op1"), "op1", { kind: "refused", reason: "deleted", deletedAt: 4 }, NOW);
    const sentFirst = applyChanges(sent, [{ kind: "upsert", note: note("n", 3) }, { kind: "delete", id: "n", revision: 4 }], "c2", NOW);

    for (const state of [refused, sentFirst]) {
      expect(state.notes.n).toBeUndefined();
      expect(visibleNotes(state)).toEqual([]);
      expect(state.outbox).toEqual([]);
      expect(state.conflicts).toMatchObject([{ noteId: "n", reason: "deleted", draft: { body: "my words" } }]);
      // The note stays deleted: the review can only let the words go or save them as a new note.
      expect(conflictChoices(state, state.conflicts[0]!)).toEqual(["discard", "save-new"]);
    }
    const saved = resolveConflict(refused, "op1", "save-new", { opId: "op2", noteId: "n2" }, at(0), NOW);
    expect(saved.outbox).toMatchObject([{ kind: "create", noteId: "n2", body: "my words" }]);
  });
});

describe("Successful write response is lost", () => {
  it("retries with the same op, and the replayed answer lands once", () => {
    const queued = markAttempted(enqueueCreate(start(), { opId: "op1", noteId: "n" }, draft("words"), NOW), "op1");
    const lost = settleOp(queued, "op1", { kind: "retry" }, NOW);
    expect(nextOp(lost, NOW).op).toEqual(nextOp(queued, NOW).op);
    // A later edit made meanwhile never changes the op that was sent.
    const edited = enqueueEdit(lost, { opId: "op2", noteId: "n" }, draft("more"), at(0, "op1"), NOW);
    expect(edited.outbox.map((op) => [op.opId, op.kind === "delete" ? "" : op.body])).toEqual([["op1", "words"], ["op2", "more"]]);
    const replayed = settleOp(edited, "op1", { kind: "saved", note: note("n", 1, "words") }, NOW);
    const again = applyChanges(replayed, [{ kind: "upsert", note: note("n", 1, "words") }], "c2", NOW);
    expect(Object.keys(again.notes)).toEqual(["n"]);
    expect(nextOp(again, NOW).op).toMatchObject({ opId: "op2", base: 1 });
  });

  it("shows its own words for a replay that carries only the revision, until the feed brings the note", () => {
    const sent = markAttempted(enqueueEdit(withNotes(note("n", 2)), { opId: "op1", noteId: "n" }, draft("mine"), at(2), NOW), "op1");
    const landed = settleOp(sent, "op1", { kind: "landed", revision: 3 }, NOW);
    expect(landed.notes.n?.revision).toBe(2);
    expect(visibleNotes(landed)).toMatchObject([{ id: "n", body: "mine", revision: 3, pending: false }]);
    // The feed's note at the same revision still applies, with Gateway's metadata.
    const fed = applyChanges(landed, [{ kind: "upsert", note: { ...note("n", 3, "mine"), source: "human" } }], "c2", NOW);
    expect(fed.notes.n).toMatchObject({ revision: 3, source: "human" });
    expect(fed.landed).toEqual({});
  });
});

describe("purge", () => {
  it("voids an op made under an older generation: lost create reply, purge, re-enable, retry", () => {
    const sent = markAttempted(enqueueCreate(start(), { opId: "op1", noteId: "n" }, draft("words"), NOW), "op1");
    const lost = settleOp(sent, "op1", { kind: "retry" }, NOW);
    // Gateway purged and memory is on again: the pull before the drain learns generation 2.
    const after = applyReset(lost, reset([], { generation: 2 }), NOW);
    expect(nextOp(after, NOW).op).toBeUndefined();
    expect(visibleNotes(after)).toEqual([]);
    expect(after.conflicts).toMatchObject([{ noteId: "n", reason: "purged", draft: { body: "words" } }]);
  });

  it("voids every op of the generation a write was refused for", () => {
    let state = withNotes(note("a", 1), note("b", 1));
    state = enqueueEdit(state, { opId: "e1", noteId: "a" }, draft("x"), at(1), NOW);
    state = enqueueDelete(state, { opId: "d1", noteId: "b" }, at(1), NOW);
    const refused = settleOp(markAttempted(state, "e1"), "e1", { kind: "refused", reason: "purged" }, NOW);
    expect(refused.outbox).toEqual([]);
    expect(refused.conflicts.map((c) => [c.noteId, c.reason])).toEqual([["a", "purged"], ["b", "purged"]]);
    expect(applyGeneration(refused, 2, NOW).generation).toBe(2);
  });
});

describe("A device misses the retention window", () => {
  it("installs snapshot and catch-up together, and reconciles the outbox", () => {
    let state = withNotes(note("kept", 2), note("stale", 1), note("moved", 1));
    state = markAttempted(enqueueCreate(state, { opId: "c1", noteId: "landed" }, draft("landed"), NOW), "c1");
    state = enqueueEdit(state, { opId: "e2", noteId: "landed" }, draft("after it"), at(0, "c1"), NOW);
    state = markAttempted(enqueueCreate(state, { opId: "c2", noteId: "old" }, draft("old"), NOW - 30 * DAY), "c2");

    // "moved" changed after the snapshot's head: later pages leave it out, and the catch-up brings it.
    const next = applyReset(state, reset([note("kept", 5), note("landed", 3)], { changes: [{ kind: "upsert", note: note("moved", 2) }] }), NOW);
    expect(Object.keys(next.notes).sort()).toEqual(["kept", "landed", "moved"]);
    expect(next.gone).toEqual({});
    expect(next.cursor).toBe("s2");
    // The create landed before: the edit behind it starts from revision 1, so another writer's change is a conflict.
    expect(next.outbox).toMatchObject([{ opId: "e2", base: 1 }]);
    expect(next.conflicts.map((c) => [c.noteId, c.reason])).toEqual([["old", "expired"]]);
  });

  it("sends no op older than 29 days, of any kind, and a fresh choice sends it again as a new op", () => {
    let state = withNotes(note("a", 1), note("b", 1));
    state = enqueueEdit(state, { opId: "old", noteId: "a" }, draft("old words"), at(1), NOW - 29 * DAY - 1);
    state = enqueueDelete(state, { opId: "new", noteId: "b" }, at(1), NOW);
    const { state: next, op } = nextOp(state, NOW);
    expect(op).toMatchObject({ opId: "new" });
    expect(next.conflicts).toMatchObject([{ noteId: "a", reason: "expired", draft: { body: "old words" } }]);
    expect(resolveConflict(next, "old", "apply-again", { opId: "fresh", noteId: "unused" }, at(1), NOW).outbox.map((o) => o.opId)).toEqual(["new", "fresh"]);
  });
});

describe("Access or a bot grant is revoked", () => {
  it("forgets every text from Gateway and holds the person's changes until a fresh snapshot", () => {
    let state = enqueueEdit(withNotes(note("a", 1)), { opId: "op1", noteId: "a" }, draft("mine"), at(1), NOW);
    state = settleOp(markAttempted(state, "op1"), "op1", { kind: "refused", reason: "changed", current: note("a", 2, "theirs") }, NOW);
    state = enqueueCreate(state, { opId: "c", noteId: "c" }, draft("queued"), NOW);
    const held = forgetNotes(state);
    expect(held.notes).toEqual({});
    expect(held.conflicts).toEqual([{ id: "op1", noteId: "a", reason: "changed", draft: draft("mine"), at: NOW }]);
    expect(visibleNotes(held)).toEqual([]);
    expect(nextOp(held, NOW).op).toBeUndefined();
    expect(enqueueCreate(held, { opId: "x", noteId: "x" }, draft("x"), NOW)).toBe(held);
    // Access came back: the fresh snapshot ends the hold, and the held create goes.
    const back = applyReset(held, reset([]), NOW);
    expect(nextOp(back, NOW).op).toMatchObject({ opId: "c" });
  });

  it("moves every waiting change to review when writing is refused, and keeps the cache", () => {
    let state = withNotes(note("a", 1), note("b", 1));
    state = enqueueEdit(state, { opId: "op1", noteId: "a" }, draft("x"), at(1), NOW);
    state = enqueueDelete(state, { opId: "op2", noteId: "b" }, at(1), NOW);
    const refused = settleOp(markAttempted(state, "op1"), "op1", { kind: "refused", reason: "forbidden" }, NOW);
    expect(refused.canWrite).toBe(false);
    expect(refused.outbox).toEqual([]);
    expect(refused.conflicts.map((c) => [c.noteId, c.draft?.body])).toEqual([["a", "x"], ["b", undefined]]);
    expect(Object.keys(refused.notes).sort()).toEqual(["a", "b"]);
    expect(conflictChoices(refused, refused.conflicts[0]!)).toEqual(["discard"]);
  });
});

describe("outbox", () => {
  it("hides a pending delete and marks pending changes", () => {
    let state = withNotes(note("a", 1), note("b", 1));
    state = enqueueDelete(state, { opId: "d", noteId: "a" }, at(1), NOW);
    state = enqueueEdit(state, { opId: "e", noteId: "b" }, draft("new words"), at(1), NOW);
    state = enqueueCreate(state, { opId: "c", noteId: "c" }, draft("fresh"), NOW);
    const rows = visibleNotes(state);
    expect(rows.map((row) => [row.id, row.pending, row.body])).toEqual([["c", true, "fresh"], ["b", true, "new words"]]);
    expect(searchNotes(rows, "body of a")).toEqual([]);
  });

  it("names the revision the person saw, though the feed moved while the editor was open", () => {
    const opened = withNotes(note("a", 2));
    const moved = applyChanges(opened, [{ kind: "upsert", note: note("a", 3, "theirs") }], "c2", NOW);
    expect(enqueueEdit(moved, { opId: "e", noteId: "a" }, draft("mine"), at(2), NOW).outbox).toMatchObject([{ base: 2 }]);
    expect(enqueueDelete(moved, { opId: "d", noteId: "a" }, at(2), NOW).outbox).toMatchObject([{ base: 2 }]);
  });

  it("merges an edit into one not tried yet, and drops a note never sent when it is deleted", () => {
    let state = withNotes(note("a", 1));
    state = enqueueEdit(state, { opId: "e1", noteId: "a" }, draft("one"), at(1), NOW);
    state = enqueueEdit(state, { opId: "e2", noteId: "a" }, draft("two"), at(1, "e1"), NOW);
    expect(state.outbox).toMatchObject([{ opId: "e2", body: "two", base: 1 }]);
    const unsent = enqueueDelete(enqueueCreate(state, { opId: "c", noteId: "n" }, draft("x"), NOW), { opId: "d", noteId: "n" }, at(0, "c"), NOW);
    expect(unsent.outbox.map((op) => op.opId)).toEqual(["e2"]);
  });

  it("queues nothing before the first snapshot, and nothing for a note it does not have", () => {
    expect(enqueueCreate(emptyMemoryState(), { opId: "c", noteId: "n" }, draft("x"), NOW).outbox).toEqual([]);
    expect(enqueueEdit(start(), { opId: "e", noteId: "x" }, draft("x"), at(1), NOW).outbox).toEqual([]);
  });

  it("keeps a changed note's draft to apply again on the revision the review showed", () => {
    const state = markAttempted(enqueueEdit(withNotes(note("a", 1)), { opId: "e", noteId: "a" }, draft("mine"), at(1), NOW), "e");
    const changed = settleOp(state, "e", { kind: "refused", reason: "changed", current: note("a", 2, "theirs") }, NOW);
    expect(changed.notes.a?.body).toBe("theirs");
    expect(conflictChoices(changed, changed.conflicts[0]!)).toEqual(["discard", "save-new", "apply-again"]);
    expect(resolveConflict(changed, "e", "apply-again", { opId: "e2", noteId: "unused" }, at(2), NOW).outbox).toMatchObject([{ opId: "e2", noteId: "a", base: 2, body: "mine" }]);
  });

  it("counts an old tried create whose note is here as landed, not expired", () => {
    let state = markAttempted(enqueueCreate(start(), { opId: "c", noteId: "n" }, draft("x"), NOW - 30 * DAY), "c");
    state = enqueueEdit(applyChanges(state, [{ kind: "upsert", note: note("n", 1, "x") }], "c2", NOW - 30 * DAY), { opId: "e", noteId: "n" }, draft("y"), at(1, "c"), NOW);
    const { state: next, op } = nextOp(state, NOW);
    expect(next.conflicts).toEqual([]);
    expect(op).toMatchObject({ opId: "e", base: 1 });
  });
});

describe("an editor opened on an older view", () => {
  it("sends a save made before a purge to review, never to the new memory", () => {
    const opened = withNotes(note("a", 1));
    const purged = applyReset(opened, reset([note("a", 1, "someone else's")], { generation: 2 }), NOW);
    const saved = enqueueEdit(purged, { opId: "e", noteId: "a" }, draft("mine"), at(1), NOW);
    expect(saved.outbox).toEqual([]);
    expect(saved.conflicts).toMatchObject([{ noteId: "a", reason: "purged", draft: { body: "mine" } }]);
  });

  it("never lets an older editor override newer words of the person's own", () => {
    const first = enqueueEdit(withNotes(note("a", 1)), { opId: "e1", noteId: "a" }, draft("newer"), at(1), NOW);
    // A second editor opened before e1 existed saves now.
    const stale = enqueueEdit(first, { opId: "e2", noteId: "a" }, draft("older"), at(1), NOW);
    expect(stale.outbox).toMatchObject([{ opId: "e1", body: "newer" }]);
    expect(stale.conflicts).toMatchObject([{ id: "e2", reason: "changed", draft: { body: "older" } }]);
    expect(enqueueDelete(first, { opId: "d", noteId: "a" }, at(1), NOW).outbox).toMatchObject([{ opId: "e1" }]);
  });

  it("keeps the newer of two saves made on the same waiting change", () => {
    const queued = enqueueEdit(withNotes(note("a", 1)), { opId: "e1", noteId: "a" }, draft("first"), at(1), NOW);
    // Two editors open on e1's words; the first saves, then the second.
    const one = enqueueEdit(queued, { opId: "e2", noteId: "a" }, draft("editor one"), at(1, "e1"), NOW);
    const two = enqueueEdit(one, { opId: "e3", noteId: "a" }, draft("editor two"), at(1, "e1"), NOW);
    expect(two.outbox).toMatchObject([{ opId: "e2", body: "editor one" }]);
    expect(two.conflicts).toMatchObject([{ id: "e3", reason: "changed", draft: { body: "editor two" } }]);
    expect(enqueueDelete(one, { opId: "d", noteId: "a" }, at(1, "e1"), NOW).outbox).toMatchObject([{ opId: "e2" }]);
  });
});

describe("words that left the feed", () => {
  it("drops a replay's words and review's copy once the note is deleted", () => {
    let state = markAttempted(enqueueEdit(withNotes(note("a", 1), note("b", 1)), { opId: "e", noteId: "a" }, draft("mine"), at(1), NOW), "e");
    state = settleOp(state, "e", { kind: "landed", revision: 2 }, NOW);
    state = markAttempted(enqueueEdit(state, { opId: "f", noteId: "b" }, draft("x"), at(1), NOW), "f");
    state = settleOp(state, "f", { kind: "refused", reason: "changed", current: note("b", 2, "theirs") }, NOW);
    // The delete of "a" fell out of the feed window: the reset shows it only by absence.
    const after = applyReset(state, reset([note("b", 2, "theirs")]), NOW);
    expect(after.landed).toEqual({});
    expect(visibleNotes(after).map((row) => row.id)).toEqual(["b"]);
    // A tombstone in the feed takes review's copy of the note with it.
    const gone = applyChanges(state, [{ kind: "delete", id: "b", revision: 3 }], "c9", NOW);
    expect(gone.conflicts[0]?.current).toBeUndefined();
  });
});

describe("read only after access comes back", () => {
  it("sends nothing held and queues nothing new", () => {
    const held = forgetNotes(enqueueEdit(withNotes(note("a", 1)), { opId: "e", noteId: "a" }, draft("mine"), at(1), NOW));
    const back = applyReset(held, reset([note("a", 1)], { canWrite: false }), NOW);
    expect(nextOp(back, NOW).op).toBeUndefined();
    expect(back.conflicts).toMatchObject([{ noteId: "a", reason: "forbidden", draft: { body: "mine" } }]);
    expect(conflictChoices(back, back.conflicts[0]!)).toEqual(["discard"]);
    expect(enqueueCreate(back, { opId: "c", noteId: "c" }, draft("x"), NOW).outbox).toEqual([]);
  });
});

describe("a write refused for a purge, then a reset that fails", () => {
  it("shows no old note and queues nothing until a reset brings the new generation", () => {
    let state = markAttempted(enqueueEdit(withNotes(note("a", 1), note("b", 1)), { opId: "e", noteId: "a" }, draft("mine"), at(1), NOW), "e");
    state = settleOp(state, "e", { kind: "refused", reason: "purged" }, NOW);
    // The pull after the refusal fails: this state stays.
    expect(visibleNotes(state)).toEqual([]);
    expect(needsSnapshot(state, NOW)).toBe(true);
    expect(nextOp(state, NOW).op).toBeUndefined();
    expect(enqueueCreate(state, { opId: "c", noteId: "c" }, draft("x"), NOW).outbox).toEqual([]);
    // An editor still open on "b" keeps its words in review.
    const late = enqueueEdit(state, { opId: "e2", noteId: "b" }, draft("late"), at(1), NOW);
    expect(late.outbox).toEqual([]);
    expect(late.conflicts.map((c) => [c.noteId, c.reason])).toEqual([["a", "purged"], ["b", "purged"]]);
    const back = applyReset(late, reset([note("x", 1)], { generation: 2 }), NOW);
    expect(visibleNotes(back).map((row) => row.id)).toEqual(["x"]);
  });
});

describe("a read answers 410 purged, then the snapshot fails", () => {
  it("shows no purged text and keeps every waiting change for review", () => {
    let state = enqueueEdit(withNotes(note("a", 1, "secret")), { opId: "e", noteId: "a" }, draft("mine"), at(1), NOW);
    state = enqueueCreate(state, { opId: "c", noteId: "c" }, draft("new"), NOW);
    const purged = forgetPurged(state, null, NOW);
    expect(purged.notes).toEqual({});
    expect(visibleNotes(purged)).toEqual([]);
    expect(nextOp(purged, NOW).op).toBeUndefined();
    expect(purged.conflicts.map((c) => [c.noteId, c.reason, c.draft?.body])).toEqual([["a", "purged", "mine"], ["c", "purged", "new"]]);
    expect(JSON.stringify(purged)).not.toContain("secret");
  });
});

describe("a note Gateway no longer has", () => {
  it("leaves the copy, with its replay's words, and the draft goes to review", () => {
    let state = markAttempted(enqueueEdit(withNotes(note("a", 1, "old text")), { opId: "e1", noteId: "a" }, draft("landed words"), at(1), NOW), "e1");
    state = settleOp(state, "e1", { kind: "landed", revision: 2 }, NOW);
    state = markAttempted(enqueueEdit(state, { opId: "e2", noteId: "a" }, draft("mine"), at(2), NOW), "e2");
    // A 412, then the note read again answers note_not_found.
    const gone = settleOp(state, "e2", { kind: "refused", reason: "deleted" }, NOW);
    expect(gone.notes).toEqual({});
    expect(gone.landed).toEqual({});
    expect(visibleNotes(gone)).toEqual([]);
    expect(gone.conflicts).toMatchObject([{ noteId: "a", reason: "deleted", draft: { body: "mine" } }]);
  });
});

describe("note IDs that name object properties", () => {
  it("keeps them through snapshot, feed, deletion and reload", () => {
    const ids = ["constructor", "__proto__", "toString"];
    let state = applyReset(start(), reset(ids.map((id) => note(id, 1))), NOW);
    state = JSON.parse(JSON.stringify(state)) as ProjectMemoryState;
    expect(visibleNotes(state).map((row) => row.id).sort()).toEqual([...ids].sort());
    state = applyChanges(state, [{ kind: "upsert", note: note("constructor", 2, "new") }, { kind: "delete", id: "__proto__", revision: 2 }], "c2", NOW);
    state = JSON.parse(JSON.stringify(state)) as ProjectMemoryState;
    expect(visibleNotes(state).map((row) => [row.id, row.revision]).sort()).toEqual([["constructor", 2], ["toString", 1]]);
    expect(applyChanges(state, [{ kind: "upsert", note: note("__proto__", 3) }], "c3", NOW).notes).not.toHaveProperty("__proto__", expect.anything());
    expect(Object.getPrototypeOf(state.notes)).toBe(Object.prototype);
    expect(enqueueEdit(state, { opId: "e", noteId: "valueOf" }, draft("x"), at(1), NOW).outbox).toEqual([]);
  });
});

describe("noteTitle", () => {
  it("takes the given title, else the first line with words, cut to 200 characters", () => {
    expect(noteTitle("  Given ", "body")).toBe("Given");
    expect(noteTitle("", "\n  \n  First line \nsecond")).toBe("First line");
    expect([...noteTitle("", "é".repeat(300))].length).toBe(200);
  });
});
