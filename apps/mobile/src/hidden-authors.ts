import type { ArtifactAuthor, MemberSummary, PageComment } from "@nexus/kit";
import type { ReportTarget } from "./report";

/**
 * Authors a person hid (App Review 1.2 and 4.7.1): their shared chats, pages and comments stop showing on this phone.
 * Each entry has one key: `person:<email or name>` when the app knows the author, else `org:<name>` for an
 * organization outside the reader's, else the content's own id (`artifact:`, `page:`, `comment:`). Content matches
 * when any of its keys is hidden. `use-hidden-authors.ts` keeps the list on the device, per account.
 *
 * `aliases`: other keys of the same person (their name, when the entry is keyed by email), so a person hidden from a
 * share also loses their comments, which name them only. `report`: whether Nexus's team was told of the hide, once the
 * app knows; `unsent` is what to send again after a failure.
 */
export type HiddenAuthor = {
  key: string;
  label: string;
  hiddenAt: string;
  aliases?: string[];
  report?: "sent" | "failed";
  unsent?: ReportTarget;
};

type ArtifactLike = {
  id: string;
  title?: string;
  mine?: boolean;
  author?: ArtifactAuthor;
  organization?: string;
  pageId?: string;
};

const lower = (value: string) => value.trim().toLowerCase();

/** Every key a shared chat or page matches on: its author by email and by name, as comments name people by either. */
export function artifactKeys(a: ArtifactLike): string[] {
  const keys = [
    `artifact:${a.id}`,
    a.pageId ? `page:${a.pageId}` : "",
    a.author?.email ? `person:${lower(a.author.email)}` : "",
    a.author?.name ? `person:${lower(a.author.name)}` : "",
    a.organization ? `org:${lower(a.organization)}` : "",
  ].filter(Boolean);
  return [...new Set(keys)];
}

/** An author's entry: keyed by email when known, with their name as an alias. */
function personEntry(author: ArtifactAuthor, hiddenAt: string): HiddenAuthor | undefined {
  const who = author.email || author.name;
  if (!who) return undefined;
  const alias = author.email && author.name && lower(author.name) !== lower(author.email) ? [`person:${lower(author.name)}`] : undefined;
  return { key: `person:${lower(who)}`, label: author.name || who, hiddenAt, ...(alias ? { aliases: alias } : {}) };
}

/**
 * What "Hide content from this author" hides for a shared chat or page: nothing of your own. From outside your
 * organization the author is not shown, so it hides the sharing organization, or this one share when that is unknown.
 * A teammate's share with no author named hides only itself: never `org:` of your own organization.
 */
export function artifactHideTarget(a: ArtifactLike, external: boolean, now = new Date()): HiddenAuthor | undefined {
  if (a.mine) return undefined;
  const hiddenAt = now.toISOString();
  const person = !external && a.author ? personEntry(a.author, hiddenAt) : undefined;
  if (person) return person;
  if (external && a.organization) return { key: `org:${lower(a.organization)}`, label: a.organization, hiddenAt };
  return { key: `artifact:${a.id}`, label: a.title || "This share", hiddenAt };
}

/**
 * What Hide hides on a page you don't own (`page/[id]`): its author when the app knows them (from the share the page
 * is read through), keyed as a shared chat's; else this page alone.
 */
export function pageHideTarget(page: { id: string; title?: string }, author: ArtifactAuthor | undefined, now = new Date()): HiddenAuthor {
  const hiddenAt = now.toISOString();
  return (author && personEntry(author, hiddenAt)) || { key: `page:${page.id}`, label: page.title || "This page", hiddenAt };
}

/** The words of the Hide action for an entry: what it hides. */
export function hideActionLabel(entry: Pick<HiddenAuthor, "key">): string {
  if (entry.key.startsWith("person:")) return "Hide content from this author";
  if (entry.key.startsWith("org:")) return "Hide content from this organization";
  if (entry.key.startsWith("page:")) return "Hide this page";
  if (entry.key.startsWith("comment:")) return "Hide this comment";
  return "Hide this share";
}

/** What kind of thing an entry hides, under its label in Settings. */
export function hiddenKindLabel(entry: Pick<HiddenAuthor, "key">): string {
  if (entry.key.startsWith("person:")) return "Person";
  if (entry.key.startsWith("org:")) return "Organization";
  if (entry.key.startsWith("page:")) return "Page";
  if (entry.key.startsWith("comment:")) return "Comment";
  return "Shared chat or page";
}

/** Every key a comment matches on. */
export function commentKeys(c: Pick<PageComment, "id" | "author">): string[] {
  return [`comment:${c.id}`, c.author ? `person:${lower(c.author)}` : ""].filter(Boolean);
}

/**
 * What "Hide comments from this person" hides: nothing of your own; this one comment when its author is not shown.
 * With `email` known (the author is a member, `commenterEmail`), it keys on the email, as a shared chat's author is,
 * with the name as an alias, so one entry hides both their comments and their shares.
 */
export function commentHideTarget(c: Pick<PageComment, "id" | "author" | "mine"> & { email?: string }, now = new Date()): HiddenAuthor | undefined {
  if (c.mine) return undefined;
  const hiddenAt = now.toISOString();
  if (!c.author) return { key: `comment:${c.id}`, label: "This comment", hiddenAt };
  return personEntry({ email: c.email, name: c.author }, hiddenAt)!;
}

/** A commenter's email: the author itself when it is one, else the one member with that name. */
export function commenterEmail(author: string | undefined, members: readonly Pick<MemberSummary, "email" | "name">[]): string | undefined {
  if (!author) return undefined;
  if (author.includes("@")) return author;
  const named = members.filter((m) => m.email && m.name && lower(m.name) === lower(author));
  return named.length === 1 ? named[0]!.email : undefined;
}

/** The entry that hides content with these keys, if any: by its key or one of its aliases. */
export function hiddenBy(list: readonly HiddenAuthor[], keys: readonly string[]): HiddenAuthor | undefined {
  return list.find((entry) => keys.includes(entry.key) || !!entry.aliases?.some((alias) => keys.includes(alias)));
}

/** Rows still shown: those with no keys (your own) and those no entry hides. The composer's reference picker uses it. */
export function withoutHidden<R extends { keys?: readonly string[] }>(rows: R[], list: readonly HiddenAuthor[]): R[] {
  return list.length ? rows.filter((row) => !row.keys || !hiddenBy(list, row.keys)) : rows;
}

/**
 * The entry once Nexus's team was told of the hide, or not: `failed` keeps what to send again. An entry the person
 * unhid meanwhile stays gone.
 */
export function markReport(list: readonly HiddenAuthor[], key: string, sent: boolean, target: ReportTarget): HiddenAuthor[] {
  return list.map((e) => {
    if (e.key !== key) return e;
    const { unsent: _unsent, ...rest } = e;
    return sent ? { ...rest, report: "sent" as const } : { ...rest, report: "failed" as const, unsent: target };
  });
}

/** What the notice says in place of hidden content: "team was told" only when the report went. */
export function hiddenNoticeText(entry: Pick<HiddenAuthor, "report">): string {
  if (entry.report === "sent") return "It stays hidden on this phone. Nexus's team was told.";
  if (entry.report === "failed") return "It stays hidden on this phone. The report to Nexus's team could not be sent.";
  return "It stays hidden on this phone.";
}

/** The comments still shown: your own always; a reply goes with its thread's first comment. */
export function visibleComments<C extends Pick<PageComment, "id" | "author" | "mine" | "threadId">>(comments: C[], list: readonly HiddenAuthor[]): C[] {
  if (!list.length) return comments;
  const gone = new Set(comments.filter((c) => !c.mine && hiddenBy(list, commentKeys(c))).map((c) => c.id));
  return comments.filter((c) => !gone.has(c.id) && !(c.threadId && gone.has(c.threadId)));
}

export function hideAuthor(list: readonly HiddenAuthor[], entry: HiddenAuthor): HiddenAuthor[] {
  return [...list.filter((e) => e.key !== entry.key), entry];
}

export function unhideAuthor(list: readonly HiddenAuthor[], key: string): HiddenAuthor[] {
  return list.filter((e) => e.key !== key);
}

/** A stored list, read defensively: anything malformed is dropped. */
export function parseHidden(raw: string | null | undefined): HiddenAuthor[] {
  if (!raw) return [];
  try {
    const value: unknown = JSON.parse(raw);
    return Array.isArray(value)
      ? value.filter((e): e is HiddenAuthor => !!e && typeof e === "object" && typeof (e as HiddenAuthor).key === "string" && typeof (e as HiddenAuthor).label === "string")
      : [];
  } catch {
    return [];
  }
}
