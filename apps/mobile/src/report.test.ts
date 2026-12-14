import { CoreError, MAX_REPORTED_ANSWER_CHARS } from "@nexus/kit";
import { describe, expect, it } from "vitest";
import {
  artifactReportTarget,
  commentReportTarget,
  contentReportBody,
  pageOwner,
  pageReportTarget,
  reportable,
  reportBody,
  reportedText,
  reportFailure,
  sharedAnswerContext,
} from "./report";

const phone = { appVersion: "1.4.0", appBuild: "212", platform: "ios" as const, osVersion: "26.1" };
const answer = { id: "m_1", role: "assistant" as const, content: "  The plan, in three steps.\n", status: "complete" as const, model: "anthropic/claude-sonnet-5-5" };

describe("report an answer", () => {
  it("sends the answer, its model and the reason as the category report", () => {
    expect(reportBody(answer, "offensive", phone)).toEqual({
      category: "report",
      message: "",
      screen: null,
      appVersion: "1.4.0",
      appBuild: "212",
      platform: "ios",
      osVersion: "26.1",
      answer: { reason: "offensive", text: "The plan, in three steps.", model: "anthropic/claude-sonnet-5-5" },
    });
    expect(reportBody({ content: "x" }, "other", { ...phone, appBuild: undefined })).toMatchObject({ appBuild: null, answer: { model: null } });
  });

  it("cuts a long answer to the Gateway's bound in characters, not UTF-16 units", () => {
    const long = "😀".repeat(MAX_REPORTED_ANSWER_CHARS + 5);
    expect(Array.from(reportedText(long))).toHaveLength(MAX_REPORTED_ANSWER_CHARS);
  });

  it("reports only a model's finished answer with words", () => {
    expect(reportable(answer)).toBe(true);
    expect(reportable({ ...answer, role: "user" })).toBe(false);
    expect(reportable({ ...answer, id: "answer" })).toBe(false);
    expect(reportable({ ...answer, status: "failed" })).toBe(false);
    expect(reportable({ ...answer, content: " \n" })).toBe(false);
  });

  it("reports shared content with what it is, its id, author and organization in the message", () => {
    const target = { kind: "page" as const, id: "art_7", pageId: "pag_7", title: "Q3 plan", author: "ana@acme.example", organization: "Acme", excerpt: "Q3 plan\n\nThe words." };
    const body = contentReportBody(target, "offensive", phone);
    expect(body).toMatchObject({ category: "report", screen: null, appBuild: "212", answer: { reason: "offensive", text: "Q3 plan\n\nThe words.", model: null } });
    expect(body.message.split("\n")).toEqual([
      "Reported shared content: Offensive or harmful",
      "Reason: offensive",
      "Kind: page",
      "Id: art_7",
      "Page: pag_7",
      "Title: Q3 plan",
      "Author: ana@acme.example",
      "Organization: Acme",
    ]);
  });

  it("tells the team when a person hid an author, as the Gateway's reason other", () => {
    const body = contentReportBody({ kind: "comment", id: "pcm_1", pageId: "pag_1", excerpt: " " }, "blocked", phone);
    expect(body.answer).toEqual({ reason: "other", text: "comment pcm_1", model: null });
    expect(body.message).toMatch(/^Blocked: /);
    expect(body.message).toContain("Reason: blocked");
    expect(body.message).toContain("Author: not shown to the reader");
  });

  it("names a shared chat's author only inside the organization", () => {
    const chat = { id: "art_2", title: "Plan", author: { email: "bo@globex.example" }, organization: "Globex", messages: [
      { id: "m1", role: "user" as const, content: "Question?" },
      { id: "m2", role: "assistant" as const, content: "Answer." },
    ] } as unknown as Parameters<typeof artifactReportTarget>[0];
    expect(artifactReportTarget(chat, false)).toMatchObject({ kind: "chat", id: "art_2", author: "bo@globex.example", excerpt: "Plan\n\nQuestion?\n\nAnswer." });
    expect(artifactReportTarget(chat, true).author).toBeUndefined();
    expect(commentReportTarget({ id: "pcm_1", pageId: "pag_1", author: "Bo", body: "Rude" })).toEqual({ kind: "comment", id: "pcm_1", pageId: "pag_1", author: "Bo", excerpt: "Rude" });
  });

  it("names the shared chat and who shared it when an answer inside it is reported", () => {
    const chat = { id: "art_9", author: { email: "bo@acme.example", name: "Bo" }, organization: "Acme" };
    const body = reportBody(answer, "wrong", phone, sharedAnswerContext(chat, false, "art_9"));
    expect(body.answer).toEqual({ reason: "wrong", text: "The plan, in three steps.", model: "anthropic/claude-sonnet-5-5" });
    expect(body.message.split("\n")).toEqual(["Reported an answer in a shared chat", "Artifact: art_9", "Shared by: bo@acme.example", "Organization: Acme"]);
    // From outside the organization, by a public link: the sharer is not named, and the link's token is left out.
    const outside = reportBody(answer, "wrong", phone, sharedAnswerContext(chat, true, "tok_secret"));
    expect(outside.message.split("\n")).toEqual(["Reported an answer in a shared chat", "Artifact: art_9", "Opened from a public link", "Shared by: not shown to the reader", "Organization: Acme"]);
    expect(outside.message).not.toContain("tok_secret");
  });

  it("decides whose a page is from its link, and the comments only when the link is not served", () => {
    expect(pageOwner({ org: "acme" }, undefined)).toBe(true);
    // The comments failed to load: the link still says it is a teammate's.
    expect(pageOwner({ artifactId: "art_1" }, undefined)).toBe(false);
    expect(pageOwner(undefined, false)).toBe(false);
    expect(pageOwner(undefined, true)).toBe(true);
    expect(pageOwner(undefined, undefined)).toBeUndefined();
  });

  it("reports a teammate's page with its author, organization and share when known", () => {
    const page = { id: "pag_3", title: "Roadmap", format: "md" as const };
    const share = { id: "art_3", author: { email: "ana@acme.example", name: "Ana" }, organization: "Acme", variant: "member" as const, mine: false };
    const target = pageReportTarget(page, share);
    expect(target).toEqual({ kind: "doc", id: "pag_3", pageId: "pag_3", title: "Roadmap", author: "ana@acme.example", organization: "Acme", artifactId: "art_3" });
    const message = contentReportBody(target, "offensive", phone).message;
    expect(message).toContain("Share: art_3");
    expect(message).toContain("Author: ana@acme.example");
    expect(message).toContain("Organization: Acme");
    // Outside the organization the author is not named; with no share, only the page.
    expect(pageReportTarget(page, { ...share, variant: "external" }).author).toBeUndefined();
    expect(pageReportTarget(page)).toEqual({ kind: "doc", id: "pag_3", pageId: "pag_3", title: "Roadmap", author: undefined, organization: undefined });
  });

  it("names why a report failed", () => {
    expect(reportFailure(new CoreError(503, "not configured", "not_configured"))).toMatch(/not set up/);
    expect(reportFailure(new CoreError(429, "limit", "feedback_limit"))).toMatch(/few minutes/);
    expect(reportFailure(new TypeError("Network request failed"))).toMatch(/Try again/);
  });
});
