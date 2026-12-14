import type { SyncedThread } from "@nexus/kit";
import type { UnifiedSession } from "@nexus/kit/session-history";
import { describe, expect, it } from "vitest";
import { hideAuthor, hiddenBy, type HiddenAuthor } from "./hidden-authors";
import { contentReportBody } from "./report";
import { sessionReportTarget, threadHideTarget, threadKeys, visibleSessions } from "./team-sessions";

const at = new Date("2026-12-09T10:00:00Z");
const phone = { appVersion: "1.4.0", appBuild: "212", platform: "ios" as const, osVersion: "26.1" };
const ana = { userId: "usr_ana", email: "Ana@Acme.example", name: "Ana" };

const thread = (threadId: string, personId: string): SyncedThread => ({
  threadId, personId, agent: "claude", model: null, status: "completed",
  totals: { inputTokens: 0, outputTokens: 0, cacheReadTokens: 0, cacheWriteTokens: 0, costUsd: "0" },
  lastSeq: 3, keyVersion: 1, lastEventAt: null, createdAt: at.toISOString(), updatedAt: at.toISOString(),
});
const synced = (threadId: string, personId: string): UnifiedSession =>
  ({ source: "synced", id: threadId, updatedAt: at.toISOString(), thread: thread(threadId, personId), origin: { kind: "unknown" } });
const chat = (id: string): UnifiedSession =>
  ({ source: "chat", id, updatedAt: at.toISOString(), origin: { kind: "chat" }, chat: { id } as Extract<UnifiedSession, { source: "chat" }>["chat"] });

describe("a teammate's session", () => {
  it("hides every session of its person, named as the member list names them", () => {
    expect(threadHideTarget(thread("thr_1", "usr_ana"), "usr_me", ana, at)).toEqual({ key: "user:usr_ana", label: "Ana", hiddenAt: at.toISOString() });
    expect(threadHideTarget(thread("thr_1", "usr_ana"), "usr_me", undefined, at)?.label).toBe("This teammate");
  });

  it("offers nothing to hide on your own session, or while the viewer is unknown", () => {
    expect(threadHideTarget(thread("thr_1", "usr_me"), "usr_me", undefined, at)).toBeUndefined();
    expect(threadHideTarget(thread("thr_1", "usr_ana"), undefined, ana, at)).toBeUndefined();
  });

  it("matches a person hidden from a shared page by their email, once the author is known", () => {
    const fromPage: HiddenAuthor = { key: "person:ana@acme.example", label: "Ana", hiddenAt: at.toISOString() };
    expect(hiddenBy([fromPage], threadKeys(thread("thr_1", "usr_ana"), ana))).toEqual(fromPage);
    expect(hiddenBy([fromPage], threadKeys(thread("thr_1", "usr_ana")))).toBeUndefined();
  });

  it("leaves Recents at once: every session of the hidden person, and nothing else", () => {
    const sessions = [synced("thr_1", "usr_ana"), synced("thr_2", "usr_me"), chat("cs_1"), synced("thr_3", "usr_ana"), synced("thr_4", "usr_bo")];
    const hidden = hideAuthor([], threadHideTarget(thread("thr_1", "usr_ana"), "usr_me", ana, at)!);
    expect(visibleSessions(sessions, hidden).map((s) => s.id)).toEqual(["thr_2", "cs_1", "thr_4"]);
    expect(visibleSessions(sessions, [])).toEqual(sessions);
  });

  it("reports the session's id, title, author and organization", () => {
    const target = sessionReportTarget(thread("thr_1", "usr_ana"), "Fix the login page", ana, "Acme");
    expect(target).toEqual({ kind: "session", id: "thr_1", title: "Fix the login page", author: "Ana@Acme.example", organization: "Acme", excerpt: "Fix the login page" });
    const body = contentReportBody(target, "offensive", phone);
    expect(body.message.split("\n")).toEqual([
      "Reported shared content: Offensive or harmful",
      "Reason: offensive",
      "Kind: session",
      "Id: thr_1",
      "Title: Fix the login page",
      "Author: Ana@Acme.example",
      "Organization: Acme",
    ]);
    expect(body.answer).toEqual({ reason: "offensive", text: "Fix the login page", model: null });
  });

  it("reports a locked session by its id, and its author by id without the member list", () => {
    const target = sessionReportTarget(thread("thr_9", "usr_ana"), undefined, undefined, undefined);
    expect(target).toMatchObject({ id: "thr_9", title: undefined, author: "member usr_ana" });
    expect(contentReportBody(target, "blocked", phone)).toMatchObject({
      message: expect.stringContaining("Author: member usr_ana"),
      answer: { reason: "other", text: "session thr_9" },
    });
  });
});
