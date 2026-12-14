import type { Session } from "@nexus/kit";
import { describe, expect, it } from "vitest";
import { appendedPage, mergeSessions, moreCursor, refreshedPages, type CloudPages } from "./cloud-pages";

/** A session made on day `day` of November, last changed at `updated` (an hour of that day). */
const made = (id: string, day: number, updated = 0, title: string | null = null) =>
  ({ id, title, createdAt: `2026-11-${String(day).padStart(2, "0")}T00:00:00Z`, updatedAt: `2026-11-${String(day).padStart(2, "0")}T${String(updated).padStart(2, "0")}:00:00Z` }) as Session;
const ids = (pages: CloudPages) => pages.sessions.map(({ id }) => id);

describe("mergeSessions", () => {
  it("keeps each session once, in the held order, then the new ones", () => {
    const merged = mergeSessions([made("cs_4", 4), made("cs_3", 3)], [made("cs_3", 3), made("cs_2", 2), made("cs_1", 1)]);
    expect(merged.map(({ id }) => id)).toEqual(["cs_4", "cs_3", "cs_2", "cs_1"]);
  });

  it("keeps the copy Gateway changed last, and the fresh one on a tie", () => {
    const [newer] = mergeSessions([made("cs_1", 1, 5, "held")], [made("cs_1", 1, 2, "fresh")]);
    expect(newer?.title).toBe("held");
    const [tie] = mergeSessions([made("cs_1", 1, 5, "held")], [made("cs_1", 1, 5, "fresh")]);
    expect(tie?.title).toBe("fresh");
  });
});

describe("refreshedPages", () => {
  it("takes the first page and its cursor when it holds nothing older", () => {
    const pages = refreshedPages(undefined, { sessions: [made("cs_2", 2), made("cs_1", 1)], nextCursor: "c_1" });
    expect(pages).toMatchObject({ nextCursor: "c_1", extended: false });
    expect(ids(pages)).toEqual(["cs_2", "cs_1"]);
    expect(refreshedPages(pages, { sessions: [made("cs_3", 3)], nextCursor: "c_3" })).toMatchObject({ nextCursor: "c_3", extended: false });
  });

  it("keeps the older pages and their cursor, and takes the newer data in the first page's range", () => {
    const held: CloudPages = { sessions: [made("cs_4", 4, 1, "old"), made("cs_3", 3), made("cs_2", 2), made("cs_1", 1)], nextCursor: "c_old", extended: true };
    const pages = refreshedPages(held, { sessions: [made("cs_5", 5), made("cs_4", 4, 9, "new")], nextCursor: "c_4" });
    expect(ids(pages)).toEqual(["cs_5", "cs_4", "cs_3", "cs_2", "cs_1"]);
    expect(pages.sessions[1]?.title).toBe("new");
    expect(pages).toMatchObject({ nextCursor: "c_old", extended: true });
  });

  it("orders sessions made at the same time by id, as Gateway does", () => {
    const held: CloudPages = { sessions: [made("cs_c", 3), made("cs_b", 2), made("cs_a", 2)], nextCursor: "c_old", extended: true };
    const pages = refreshedPages(held, { sessions: [made("cs_c", 3), made("cs_b", 2)], nextCursor: "c_b" });
    expect(ids(pages)).toEqual(["cs_c", "cs_b", "cs_a"]);
  });

  it("drops a held session in the first page's range that Gateway no longer lists", () => {
    const held: CloudPages = { sessions: [made("cs_4", 4), made("cs_3", 3), made("cs_2", 2), made("cs_1", 1)], nextCursor: null, extended: true };
    const pages = refreshedPages(held, { sessions: [made("cs_4", 4), made("cs_2", 2)], nextCursor: "c_2" });
    expect(ids(pages)).toEqual(["cs_4", "cs_2", "cs_1"]);
    expect(moreCursor(pages)).toBeNull();
  });

  it("replaces everything with a first page that is also the last, as from an older Gateway", () => {
    const held: CloudPages = { sessions: [made("cs_2", 2), made("cs_1", 1)], nextCursor: "c_old", extended: true };
    const pages = refreshedPages(held, { sessions: [made("cs_2", 2)], nextCursor: null });
    expect(ids(pages)).toEqual(["cs_2"]);
    expect(pages).toMatchObject({ nextCursor: null, extended: false });
  });
});

describe("appendedPage", () => {
  it("adds the next page, dedupes the session on both pages, and moves the cursor", () => {
    const held: CloudPages = { sessions: [made("cs_3", 3), made("cs_2", 2)], nextCursor: "c_2", extended: false };
    const pages = appendedPage(held, { sessions: [made("cs_2", 2), made("cs_1", 1)], nextCursor: "c_1" });
    expect(ids(pages)).toEqual(["cs_3", "cs_2", "cs_1"]);
    expect(pages).toMatchObject({ nextCursor: "c_1", extended: true });
  });

  it("stops at a null cursor", () => {
    const held: CloudPages = { sessions: [made("cs_2", 2)], nextCursor: "c_2", extended: false };
    expect(moreCursor(held)).toBe("c_2");
    expect(moreCursor(appendedPage(held, { sessions: [made("cs_1", 1)], nextCursor: null }))).toBeNull();
    expect(moreCursor(undefined)).toBeNull();
  });
});
