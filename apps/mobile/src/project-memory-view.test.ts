import {
  applyChanges,
  applyReset,
  emptyMemoryState,
  enqueueDelete,
  enqueueEdit,
  markAttempted,
  resolveConflict,
  seenOf,
  settleOp,
  visibleNotes,
  type ProjectMemoryState,
  type ProjectNote,
} from "@nexus/kit";
import { describe, expect, it } from "vitest";
import { closesEditor, reviewBasis, reviewChoices, savedChange, writable } from "./project-memory-view";

const NOW = Date.parse("2026-12-19T12:00:00.000Z");
const note = (id: string, revision: number, body = `body of ${id}`): ProjectNote => ({ id, revision, title: id, body, tags: [], updatedAt: "2026-12-19T12:00:00.000Z" });
const synced = (...notes: ProjectNote[]): ProjectMemoryState =>
  applyChanges({ ...emptyMemoryState(), generation: 1 }, notes.map((n) => ({ kind: "upsert" as const, note: n })), "c1", NOW);
const draft = { title: "Mine", body: "my words", tags: [] };
const reset = (generation: number, canWrite: boolean) => ({ generation, canWrite, notes: [note("a", 1)], cursor: "s1", changes: [], changesCursor: "s2" });

describe("a save on the phone", () => {
  it("reports what came of it, so the editor closes only when the words were kept", () => {
    const opened = synced(note("a", 1));
    const seen = { revision: 1, generation: 1 };
    const save = (stored: ProjectMemoryState) => savedChange(stored, enqueueEdit(stored, { opId: "e", noteId: "a" }, draft, seen, NOW));
    expect(save(opened)).toBe("queued");
    // Write access went while the editor was open: nothing is kept, and the words stay in the editor.
    expect(save(applyReset(opened, reset(1, false), NOW))).toBe("refused");
    // The memory was purged while the editor was open: the words wait in review.
    expect(save(applyReset(opened, reset(2, true), NOW))).toBe("review");
  });

  it("offers writing only with a known generation, write access, no hold and memory on", () => {
    const ready = synced(note("a", 1));
    expect(writable(ready, "synced")).toBe(true);
    expect(writable(emptyMemoryState(), "synced")).toBe(false);
    expect(writable({ ...ready, canWrite: false }, "synced")).toBe(false);
    expect(writable({ ...ready, held: true }, "synced")).toBe(false);
    expect(writable(ready, "paused")).toBe(false);
  });

  it("closes the editor only once its words are kept, or when it holds nothing typed", () => {
    expect(closesEditor("queued", false)).toBe(true);
    expect(closesEditor("review", false)).toBe(true);
    // A storage failure or a refused save keeps the editor open with the words.
    expect(closesEditor("failed", false)).toBe(false);
    expect(closesEditor("refused", false)).toBe(false);
    expect(closesEditor(undefined, true)).toBe(true);
  });

  it("applies a reviewed change again only on what review showed, never over a newer waiting draft", () => {
    let state = markAttempted(enqueueEdit(synced(note("a", 1)), { opId: "e", noteId: "a" }, draft, { revision: 1, generation: 1 }, NOW), "e");
    state = settleOp(state, "e", { kind: "refused", reason: "changed", current: note("a", 3, "theirs") }, NOW);
    const conflict = state.conflicts[0]!;
    // The basis is taken when the review sheet opens: the note review shows, and no waiting op of the person's.
    const basis = reviewBasis(state, conflict);
    expect(basis).toEqual({ revision: 3, generation: 1 });
    // Meanwhile the person saves newer words on the note in another editor.
    const row = visibleNotes(state).find((entry) => entry.id === "a")!;
    state = enqueueEdit(state, { opId: "e2", noteId: "a" }, { ...draft, body: "newer words" }, seenOf(state, row), NOW);
    // "Apply again" on the basis shown does not replace the newer draft: it goes back to review.
    const before = state;
    const after = resolveConflict(state, conflict.id, "apply-again", { opId: "e3", noteId: "a" }, basis!, NOW);
    expect(after.outbox).toMatchObject([{ opId: "e2", body: "newer words" }]);
    expect(savedChange(before, after)).toBe("review");
  });

  it("withholds Apply again while a newer change of the person's waits on the note, queued before review opened", () => {
    let state = markAttempted(enqueueEdit(synced(note("a", 1)), { opId: "e", noteId: "a" }, draft, { revision: 1, generation: 1 }, NOW), "e");
    state = settleOp(state, "e", { kind: "refused", reason: "changed", current: note("a", 3, "theirs") }, NOW);
    // Before opening review, the person saves newer words on the note: review does not show them.
    const row = visibleNotes(state).find((entry) => entry.id === "a")!;
    state = enqueueEdit(state, { opId: "e2", noteId: "a" }, { ...draft, body: "newer words" }, seenOf(state, row), NOW);
    const conflict = state.conflicts[0]!;
    const basis = reviewBasis(state, conflict);
    expect(basis).toBeUndefined();
    expect(reviewChoices(["discard", "save-new", "apply-again"], basis, true)).toEqual(["discard", "save-new"]);
  });

  it("withholds Apply again while a delete of the person's waits on the note, though the delete hides its row", () => {
    let state = markAttempted(enqueueEdit(synced(note("a", 1)), { opId: "e", noteId: "a" }, draft, { revision: 1, generation: 1 }, NOW), "e");
    state = settleOp(state, "e", { kind: "refused", reason: "changed", current: note("a", 3, "theirs") }, NOW);
    const row = visibleNotes(state).find((entry) => entry.id === "a")!;
    state = enqueueDelete(state, { opId: "d", noteId: "a" }, seenOf(state, row), NOW);
    expect(visibleNotes(state).some((entry) => entry.id === "a")).toBe(false);
    expect(reviewBasis(state, state.conflicts[0]!)).toBeUndefined();
  });

  it("offers Apply again only when review shows the note now, and only discard without write access", () => {
    let state = markAttempted(enqueueEdit(synced(note("a", 1)), { opId: "e", noteId: "a" }, draft, { revision: 1, generation: 1 }, NOW), "e");
    state = settleOp(state, "e", { kind: "refused", reason: "invalid" }, NOW);
    const conflict = { ...state.conflicts[0]!, reason: "changed" as const };
    expect(conflict.current).toBeUndefined();
    const all = ["discard", "save-new", "apply-again"] as const;
    expect(reviewChoices(all, reviewBasis(state, conflict), true)).toEqual(["discard", "save-new"]);
    expect(reviewChoices(all, { revision: 1, generation: 1 }, true)).toEqual(all);
    expect(reviewChoices(all, { revision: 1, generation: 1 }, false)).toEqual(["discard"]);
  });
});
