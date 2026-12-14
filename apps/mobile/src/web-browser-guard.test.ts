import { readdirSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { join, relative } from "node:path";
import { describe, expect, it } from "vitest";

// App Review 3.1.1: every Nexus web page has Buy credits in its sidebar, so a Nexus page must open in Safari marked
// `via=ios`, never in the in-app browser. `openWeb` (web-links.ts) decides where a link opens; auth.tsx runs the
// sign-in session. No other file may reach expo-web-browser.
const ALLOWED = ["web-links.ts", "auth.tsx"];
const SRC = fileURLToPath(new URL(".", import.meta.url));

function sources(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) return sources(path);
    return /\.tsx?$/.test(entry.name) && !/\.test\./.test(entry.name) ? [path] : [];
  });
}

describe("the in-app browser", () => {
  it("is opened only through web-links.ts and auth.tsx", () => {
    const files = sources(SRC);
    expect(files.length).toBeGreaterThan(ALLOWED.length);
    const reaching = files
      .filter((file) => /(?:from\s+|import\s*\(\s*|require\s*\(\s*|import\s+)["']expo-web-browser["']/.test(readFileSync(file, "utf8")))
      .map((file) => relative(SRC, file).split("\\").join("/"))
      .filter((file) => !ALLOWED.includes(file));
    expect(reaching).toEqual([]);
  });
});
