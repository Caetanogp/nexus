import type { MemberSummary, SyncedThread } from "@nexus/kit";
import type { UnifiedSession } from "@nexus/kit/session-history";
import { hiddenBy, type HiddenAuthor } from "./hidden-authors";
import type { ReportTarget } from "./report";

/**
 * A teammate's synced session (App Review 1.2): Report it, and hide its author. Recents lists teammates'
 * team-visible sessions. A hidden author's sessions leave every session list at once, and opening one shows the hidden
 * notice. The entry's key is `user:<person id>`, since a session list knows the person's id and not their email.
 * A session also matches `thread:<id>`, and `person:<email or name>` once the app knows its author.
 */

type ThreadLike = Pick<SyncedThread, "threadId" | "personId">;
/** The session's author, as the organization's member list names them. */
export type SessionAuthor = Pick<MemberSummary, "userId" | "email" | "name">;

const lower = (value: string) => value.trim().toLowerCase();

/** Every key a synced session matches on. */
export function threadKeys(thread: ThreadLike, author?: SessionAuthor): string[] {
  const who = author?.email || author?.name;
  return [`thread:${thread.threadId}`, `user:${thread.personId}`, who ? `person:${lower(who)}` : ""].filter(Boolean);
}

/**
 * What "Hide content from this person" hides for a synced session: every session of its person. Nothing while the
 * viewer is unknown, and nothing on your own session.
 */
export function threadHideTarget(thread: ThreadLike, viewerId: string | undefined, author?: SessionAuthor, now = new Date()): HiddenAuthor | undefined {
  if (!viewerId || thread.personId === viewerId) return undefined;
  return { key: `user:${thread.personId}`, label: author?.name || author?.email || "This teammate", hiddenAt: now.toISOString() };
}

/** The sessions still listed: a chat always; a synced session unless its person or the session is hidden. */
export function visibleSessions<S extends UnifiedSession>(sessions: readonly S[], hidden: readonly HiddenAuthor[]): S[] {
  if (!hidden.length) return sessions as S[];
  return sessions.filter((session) => session.source !== "synced" || !hiddenBy(hidden, threadKeys(session.thread)));
}

/**
 * A teammate's session as a report names it: its id, its title when this phone opened it, its author and the
 * organization. Without the member list, the author is the person's id, so Nexus's team can still find them.
 */
export function sessionReportTarget(thread: ThreadLike, title: string | undefined, author: SessionAuthor | undefined, organization: string | undefined): ReportTarget {
  const name = title?.trim() || undefined;
  return {
    kind: "session",
    id: thread.threadId,
    title: name,
    author: author?.email || author?.name || `member ${thread.personId}`,
    organization,
    excerpt: name,
  };
}
