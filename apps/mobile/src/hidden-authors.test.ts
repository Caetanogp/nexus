import { describe, expect, it } from "vitest";
import {
  artifactHideTarget,
  artifactKeys,
  commentHideTarget,
  commenterEmail,
  hiddenBy,
  hiddenNoticeText,
  hideActionLabel,
  hideAuthor,
  markReport,
  pageHideTarget,
  parseHidden,
  unhideAuthor,
  visibleComments,
  withoutHidden,
  type HiddenAuthor,
} from "./hidden-authors";

const at = new Date("2026-12-09T10:00:00Z");
const entry = (key: string): HiddenAuthor => ({ key, label: key, hiddenAt: at.toISOString() });
const comment = (id: string, author: string | undefined, extra: { mine?: boolean; threadId?: string } = {}) => ({ id, author, mine: false, ...extra });

describe("hidden authors", () => {
  it("hides a teammate's share by its author, and an outside one by its organization", () => {
    const teammate = { id: "art_1", author: { email: "Ana@Acme.example", name: "Ana" }, organization: "Acme" };
    expect(artifactHideTarget(teammate, false, at)).toEqual({ key: "person:ana@acme.example", label: "Ana", hiddenAt: at.toISOString(), aliases: ["person:ana"] });
    expect(artifactHideTarget({ id: "art_2", author: {}, organization: "Globex" }, true, at)?.key).toBe("org:globex");
    // Outside, with no organization named: only this share.
    expect(artifactHideTarget({ id: "art_3", title: "Plan", author: {} }, true, at)).toMatchObject({ key: "artifact:art_3", label: "Plan" });
  });

  it("offers nothing to hide on your own share or comment", () => {
    expect(artifactHideTarget({ id: "art_1", mine: true, author: { email: "me@acme.example" } }, false)).toBeUndefined();
    expect(commentHideTarget({ id: "pcm_1", author: "Me", mine: true })).toBeUndefined();
  });

  it("matches a share on any of its keys", () => {
    const share = { id: "art_9", pageId: "pag_9", author: { email: "bo@globex.example" }, organization: "Globex" };
    expect(artifactKeys(share)).toEqual(["artifact:art_9", "page:pag_9", "person:bo@globex.example", "org:globex"]);
    expect(hiddenBy([entry("org:globex")], artifactKeys(share))?.key).toBe("org:globex");
    expect(hiddenBy([entry("page:pag_9")], artifactKeys(share))?.key).toBe("page:pag_9");
    expect(hiddenBy([entry("org:initech")], artifactKeys(share))).toBeUndefined();
  });

  it("filters a hidden person's comments, and the replies to a hidden thread, never your own", () => {
    const comments = [
      comment("pcm_1", "Bo"),
      comment("pcm_2", "Ana", { threadId: "pcm_1" }),
      comment("pcm_3", "Ana"),
      comment("pcm_4", "Bo", { threadId: "pcm_3" }),
      comment("pcm_5", "bo", { mine: true }),
      comment("pcm_6", undefined),
    ];
    const hidden = [entry("person:bo")];
    expect(visibleComments(comments, hidden).map((c) => c.id)).toEqual(["pcm_3", "pcm_5", "pcm_6"]);
    // An author not shown hides only that comment.
    expect(commentHideTarget(comments[5]!, at)?.key).toBe("comment:pcm_6");
    expect(visibleComments(comments, [entry("comment:pcm_6")]).map((c) => c.id)).not.toContain("pcm_6");
    expect(visibleComments(comments, [])).toBe(comments);
  });

  it("hides only the share, never your own organization, when a teammate's share names no author", () => {
    const teammate = { id: "art_4", title: "Notes", author: {}, organization: "Acme" };
    expect(artifactHideTarget(teammate, false, at)).toMatchObject({ key: "artifact:art_4", label: "Notes" });
    // From outside, the sharing organization is another one: it is still what Hide hides.
    expect(artifactHideTarget(teammate, true, at)?.key).toBe("org:acme");
  });

  it("hides a teammate's page by its author when known, else the page alone, and names the action for it", () => {
    const byAuthor = pageHideTarget({ id: "pag_1", title: "Plan" }, { email: "Ana@Acme.example", name: "Ana" }, at);
    expect(byAuthor).toMatchObject({ key: "person:ana@acme.example", label: "Ana", aliases: ["person:ana"] });
    expect(hideActionLabel(byAuthor)).toBe("Hide content from this author");
    const alone = pageHideTarget({ id: "pag_1", title: "Plan" }, undefined, at);
    expect(alone).toEqual({ key: "page:pag_1", label: "Plan", hiddenAt: at.toISOString() });
    expect(hideActionLabel(alone)).toBe("Hide this page");
    expect(pageHideTarget({ id: "pag_2" }, {}, at)).toMatchObject({ key: "page:pag_2", label: "This page" });
    expect(hideActionLabel({ key: "org:globex" })).toBe("Hide content from this organization");
    expect(hideActionLabel({ key: "artifact:art_1" })).toBe("Hide this share");
  });

  it("matches one person across shares (email) and comments (name)", () => {
    // A commenter who is a member is keyed by email, with the name as an alias.
    const members = [{ email: "bo@acme.example", name: "Bo" }, { email: "ana@acme.example", name: "Ana" }, { email: "ana2@acme.example", name: "Ana" }];
    expect(commenterEmail("Bo", members)).toBe("bo@acme.example");
    expect(commenterEmail("Ana", members)).toBeUndefined();
    expect(commenterEmail("cy@acme.example", [])).toBe("cy@acme.example");
    const byComment = commentHideTarget({ id: "pcm_1", author: "Bo", mine: false, email: "bo@acme.example" }, at)!;
    expect(byComment).toMatchObject({ key: "person:bo@acme.example", label: "Bo", aliases: ["person:bo"] });
    const share = { id: "art_1", author: { email: "bo@acme.example", name: "Bo" } };
    expect(hiddenBy([byComment], artifactKeys(share))?.key).toBe("person:bo@acme.example");
    expect(visibleComments([comment("pcm_2", "Bo")], [byComment])).toEqual([]);
    // Hidden from a share: their comments go too.
    const byShare = artifactHideTarget(share, false, at)!;
    expect(visibleComments([comment("pcm_2", "Bo"), comment("pcm_3", "Cy")], [byShare]).map((c) => c.id)).toEqual(["pcm_3"]);
    // Hidden by name from a comment: their shares go too.
    expect(hiddenBy([entry("person:bo")], artifactKeys(share))?.key).toBe("person:bo");
  });

  it("leaves hidden authors' shares out of the composer's reference picker, never your own", () => {
    const rows = [
      { id: "art_1", keys: artifactKeys({ id: "art_1", author: { email: "bo@globex.example" }, organization: "Globex" }) },
      { id: "art_2", keys: artifactKeys({ id: "art_2", author: { email: "ana@acme.example" } }) },
      { id: "art_3", keys: undefined },
    ];
    expect(withoutHidden(rows, [entry("org:globex")]).map((r) => r.id)).toEqual(["art_2", "art_3"]);
    expect(withoutHidden(rows, [entry("artifact:art_3")]).map((r) => r.id)).toEqual(["art_1", "art_2", "art_3"]);
    expect(withoutHidden(rows, [])).toBe(rows);
  });

  it("says the team was told only once the report went, and keeps a failed one to send again", () => {
    const target = { kind: "chat" as const, id: "art_1" };
    const list = [entry("person:bo"), entry("org:globex")];
    expect(hiddenNoticeText(list[0]!)).toBe("It stays hidden on this phone.");
    const failed = markReport(list, "person:bo", false, target);
    expect(failed[0]).toMatchObject({ report: "failed", unsent: target });
    expect(hiddenNoticeText(failed[0]!)).toBe("It stays hidden on this phone. The report to Nexus's team could not be sent.");
    expect(failed[1]).toBe(list[1]);
    const sent = markReport(failed, "person:bo", true, target);
    expect(sent[0]).toEqual({ ...entry("person:bo"), report: "sent" });
    expect(hiddenNoticeText(sent[0]!)).toBe("It stays hidden on this phone. Nexus's team was told.");
    // Unhidden while the report was on its way: it stays gone.
    expect(markReport([], "person:bo", true, target)).toEqual([]);
  });

  it("adds, removes and reads the stored list", () => {
    const list = hideAuthor(hideAuthor([], entry("org:globex")), entry("org:globex"));
    expect(list).toHaveLength(1);
    expect(unhideAuthor(list, "org:globex")).toEqual([]);
    expect(parseHidden(JSON.stringify(list))).toEqual(list);
    expect(parseHidden("not json")).toEqual([]);
    expect(parseHidden(JSON.stringify([{ key: 1 }, null, entry("person:bo")]))).toEqual([entry("person:bo")]);
  });
});
