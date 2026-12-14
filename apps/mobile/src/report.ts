import {
  CoreError,
  MAX_REPORTED_ANSWER_CHARS,
  type AnswerReportReason,
  type ArtifactDetail,
  type ChatSessionMessage,
  type Feedback,
  type PageComment,
  type PageDetail,
  type PageLink,
} from "@nexus/kit";
import type { Device } from "./diagnostics";
import { kindOf } from "./library";

/**
 * Report an answer (App Review 1.2): a person reports a model's answer to Nexus's team. The Gateway posts it to
 * the feedback channel in Slack (`POST /v1/diagnostics/feedback`, category `report`), with the reason, the model, the
 * answer as the app showed it, and the person's name, email and organization. Shared chats, pages and comments go the
 * same way (`contentReportBody`).
 */

export const REASONS: { id: AnswerReportReason; label: string }[] = [
  { id: "offensive", label: "Offensive or harmful" },
  { id: "wrong", label: "Wrong or misleading" },
  { id: "other", label: "Something else" },
];

/** What the sheet says goes with a report. */
export const WHAT_IS_SENT =
  "Nexus's team gets this answer, the model that wrote it, and your name, email and organization. The report stays in Nexus's feedback channel until the team deletes it, also after you delete the chat.";

/** A model's finished answer with words: not a question, not one still streaming, not a failure's message. */
export function reportable(m: Pick<ChatSessionMessage, "id" | "role" | "content" | "status">): boolean {
  return m.role === "assistant" && m.id !== "answer" && m.status === "complete" && !!m.content.trim();
}

/** An answer's text as a report carries it: trimmed, and cut to the Gateway's bound in characters (code points). */
export function reportedText(text: string): string {
  return Array.from(text.trim()).slice(0, MAX_REPORTED_ANSWER_CHARS).join("").trim();
}

/**
 * Where a reported answer was read, when it was inside a shared chat: the artifact's id, who shared it (never shown to
 * a reader outside the organization) and the sharing organization. `publicLink`: it was opened by a public link's token,
 * which the report leaves out.
 */
export type SharedAnswerContext = { artifactId: string; author?: string; organization?: string; publicLink?: boolean };

/** A shared chat's context for its answers' reports. */
export function sharedAnswerContext(a: Pick<ArtifactDetail, "id" | "author" | "organization">, external: boolean, openedWith: string): SharedAnswerContext {
  return {
    artifactId: a.id,
    author: external ? undefined : a.author.email || a.author.name || undefined,
    organization: a.organization,
    ...(openedWith !== a.id ? { publicLink: true } : {}),
  };
}

/**
 * The body of `POST /v1/diagnostics/feedback` for a report. The phone sends no note and no screen. An answer inside a
 * shared chat (`shared`) names the chat and who shared it in the message, so the team can find it.
 */
export function reportBody(answer: Pick<ChatSessionMessage, "content" | "model">, reason: AnswerReportReason, device: Device, shared?: SharedAnswerContext): Feedback {
  const message = shared
    ? [
        "Reported an answer in a shared chat",
        `Artifact: ${shared.artifactId}`,
        shared.publicLink ? "Opened from a public link" : "",
        `Shared by: ${field(shared.author) || "not shown to the reader"}`,
        shared.organization ? `Organization: ${field(shared.organization)}` : "",
      ].filter(Boolean).join("\n")
    : "";
  return {
    category: "report",
    message,
    screen: null,
    appVersion: device.appVersion,
    appBuild: device.appBuild ?? null,
    platform: device.platform,
    osVersion: device.osVersion,
    answer: { reason, text: reportedText(answer.content), model: answer.model || null },
  };
}

/**
 * Shared content made by someone else (App Review 1.2 and 4.7.1): a shared chat, a page, a site, a doc or a page's
 * comment. `id` is the artifact's, the page's or the comment's own id; `excerpt` is what the app showed of it.
 */
export type ReportTarget = {
  kind: "chat" | "session" | "page" | "doc" | "site" | "sheet" | "board" | "comment";
  id: string;
  pageId?: string;
  title?: string;
  /** Who made it, when the app knows: a reader outside the sharing organization is not told. */
  author?: string;
  /** The sharing organization's name, when the app knows it. */
  organization?: string;
  excerpt?: string;
  /** The share a page was read through, when it is not `id` itself. */
  artifactId?: string;
};

/**
 * Whether the reader owns a page, from the page's own link (`GET /v1/pages/{id}/link`): Gateway gives its owner `org`
 * and anyone else the share they read it through. An older Gateway does not serve the link: then the comments' `owner`,
 * when they loaded. Undefined: not known, so the screen offers no Report.
 */
export function pageOwner(link: Pick<PageLink, "org" | "artifactId"> | undefined, commentsOwner: boolean | undefined): boolean | undefined {
  if (link?.org) return true;
  if (link?.artifactId) return false;
  return commentsOwner;
}

/**
 * A page you don't own (`page/[id]`) as a report names it. `share` is the share it is read through, when Gateway named
 * one (`GET /v1/pages/{id}/link`): its author, unless the reader is outside the organization, and the organization.
 */
export function pageReportTarget(
  page: Pick<PageDetail, "id" | "title" | "format">,
  share?: Pick<ArtifactDetail, "id" | "author" | "organization" | "variant" | "mine">,
): ReportTarget {
  const external = share?.variant === "external" && !share.mine;
  return {
    kind: kindOf(page.format),
    id: page.id,
    pageId: page.id,
    title: page.title,
    author: share && !external ? share.author.email || share.author.name || undefined : undefined,
    organization: share?.organization,
    ...(share ? { artifactId: share.id } : {}),
  };
}

/** A shared chat or page as a report names it. Its author only when the app shows it: never from outside the organization. */
export function artifactReportTarget(a: Pick<ArtifactDetail, "id" | "kind" | "pageId" | "pageFormat" | "title" | "author" | "organization" | "messages">, external: boolean): ReportTarget {
  const firstAnswer = a.messages.find((m) => m.role === "assistant" && m.content.trim())?.content;
  return {
    kind: a.kind === "page" ? kindOf(a.pageFormat) : a.kind === "session" ? "session" : "chat",
    id: a.id,
    pageId: a.pageId,
    title: a.title,
    author: external ? undefined : a.author.email || a.author.name,
    organization: a.organization,
    excerpt: [a.title, a.messages.find((m) => m.role === "user")?.content, firstAnswer].filter(Boolean).join("\n\n"),
  };
}

/** A page's comment as a report names it. */
export function commentReportTarget(c: Pick<PageComment, "id" | "pageId" | "author" | "body">): ReportTarget {
  return { kind: "comment", id: c.id, pageId: c.pageId, author: c.author, excerpt: c.body };
}

/** Why a person reports shared content: a reason from the list, or `blocked` when they hid its author. */
export type ContentReportReason = AnswerReportReason | "blocked";

export const WHAT_IS_SENT_CONTENT =
  "Nexus's team gets what it is, its id, its words as the app showed them, who shared it if the app knows, and your name, email and organization.";

const MAX_FIELD_CHARS = 300;
const field = (value: string | undefined) => (value ? Array.from(value.replace(/\s+/g, " ").trim()).slice(0, MAX_FIELD_CHARS).join("") : "");

/**
 * The body of `POST /v1/diagnostics/feedback` for shared content. The Gateway takes only a reported answer with the
 * category `report`, so the content's words go in `answer.text`, and what it is goes in the message. A hidden author
 * goes as the reason `other`, and the message says "Blocked".
 */
export function contentReportBody(target: ReportTarget, reason: ContentReportReason, device: Device): Feedback {
  const lines = [
    reason === "blocked" ? "Blocked: the person hid content from this author." : `Reported shared content: ${REASONS.find((r) => r.id === reason)?.label ?? reason}`,
    `Reason: ${reason}`,
    `Kind: ${target.kind}`,
    `Id: ${target.id}`,
    target.pageId && target.pageId !== target.id ? `Page: ${target.pageId}` : "",
    target.artifactId && target.artifactId !== target.id ? `Share: ${target.artifactId}` : "",
    target.title ? `Title: ${field(target.title)}` : "",
    `Author: ${field(target.author) || "not shown to the reader"}`,
    target.organization ? `Organization: ${field(target.organization)}` : "",
  ].filter(Boolean);
  const words = reportedText(target.excerpt || target.title || "") || `${target.kind} ${target.id}`;
  return {
    category: "report",
    message: lines.join("\n"),
    screen: null,
    appVersion: device.appVersion,
    appBuild: device.appBuild ?? null,
    platform: device.platform,
    osVersion: device.osVersion,
    answer: { reason: reason === "blocked" ? "other" : reason, text: words, model: null },
  };
}

/** The words for a failed report: the Gateway's 503 is a channel no one set up, its 429 a limit; else try again. */
export function reportFailure(error: unknown): string {
  if (error instanceof CoreError && error.status === 503) return "Reports are not set up on this server yet.";
  if (error instanceof CoreError && error.status === 429) return "You sent a lot of reports just now. Try again in a few minutes.";
  return "The report did not send. Try again.";
}
