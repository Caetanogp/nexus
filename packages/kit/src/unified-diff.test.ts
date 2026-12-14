import { describe, expect, it } from "vitest";
import { parseUnifiedDiff } from "./unified-diff";

describe("parsing a Git unified diff", () => {
  it("keeps hunk headers and line prefixes and counts only edits", () => {
    const files = parseUnifiedDiff([
      "diff --git a/notes with spaces.txt b/notes with spaces.txt",
      "index 42f0000..e32f000 100644",
      "--- a/notes with spaces.txt\t",
      "+++ b/notes with spaces.txt\t",
      "@@ -1,2 +1,3 @@",
      " same",
      "--- a line that looks like a file header",
      "+++ another line that looks like a file header",
      "+new line",
      "@@ -12 +13 @@ title",
      "-last",
      "+changed",
      "\\ No newline at end of file",
      "",
    ].join("\n"));
    expect(files).toMatchObject([{
      path: "notes with spaces.txt", added: 3, removed: 2, hunks: [
        { header: "@@ -1,2 +1,3 @@", lines: [
          { kind: "context", text: " same" },
          { kind: "remove", text: "--- a line that looks like a file header" },
          { kind: "add", text: "+++ another line that looks like a file header" },
          { kind: "add", text: "+new line" },
        ] },
        { header: "@@ -12 +13 @@ title", lines: [
          { kind: "remove", text: "-last" },
          { kind: "add", text: "+changed" },
          { kind: "context", text: "\\ No newline at end of file" },
        ] },
      ],
    }]);
  });

  it("finds additions, deletions, quoted renames and binary changes in the same patch", () => {
    const files = parseUnifiedDiff([
      "diff --git a/new b/new",
      "--- /dev/null",
      "+++ b/new",
      "@@ -0,0 +1 @@",
      "+hello",
      "diff --git a/old b/old",
      "--- a/old",
      "+++ /dev/null",
      "@@ -1 +0,0 @@",
      "-goodbye",
      'diff --git a/before "b/caf\\303\\251.txt"',
      "similarity index 100%",
      "rename from before",
      'rename to "caf\\303\\251.txt"',
      "diff --git a/a b/icon.png b/a b/icon.png",
      "Binary files a/a b/icon.png and b/a b/icon.png differ",
    ].join("\n"));
    expect(files.map(({ path, added, removed, hunks }) => [path, added, removed, hunks.length])).toEqual([
      ["new", 1, 0, 1],
      ["old", 0, 1, 1],
      ["café.txt", 0, 0, 0],
      ["a b/icon.png", 0, 0, 0],
    ]);
    expect(files[3]?.headers).toContain("Binary files a/a b/icon.png and b/a b/icon.png differ");
  });

  it("reads an empty patch and a patch cut in the last hunk", () => {
    expect(parseUnifiedDiff("")).toEqual([]);
    expect(parseUnifiedDiff("diff --git a/a b/a\r\n@@ -1 +1,2 @@\r\n same\r\n+some")).toMatchObject([
      { path: "a", added: 1, removed: 0, hunks: [{ lines: [
        { kind: "context", text: " same" },
        { kind: "add", text: "+some" },
      ] }] },
    ]);
  });
});
