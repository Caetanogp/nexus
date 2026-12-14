#!/usr/bin/env node
// Proves a release bundle has no debug-only sign-in with an API key (src/app/dev/key-sign-in.tsx). It builds the
// production bundle the Release build embeds (`expo export`, NODE_ENV=production, minified, Hermes bytecode) and
// searches every file of it for the path's words.
//
//   node scripts/release-bundle-check.mjs                    build a production Android bundle, then check it
//   node scripts/release-bundle-check.mjs --bundle-dir DIR   check a bundle exported before
//
// Exit 0: none of the path is there. 1: some of it is. 2: inconclusive (no bundle, or the bundle lacks words every
// build has, so the search did not reach the app's code). 2 is not a pass.
import { execFileSync } from "node:child_process";
import { mkdtempSync, readdirSync, readFileSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";

/** Words of the debug path: its route, the auth property it adds, and the copy only it shows. */
export const FORBIDDEN = ["key-sign-in", "keepTestSignIn", "The test Gateway refused this API key", "Only a test Gateway on this machine"];
/** Words every build has, from the same files: the sign-in screen, and a sibling of the auth property. */
export const EXPECTED = ["Sign in to Nexus", "signInStatus"];

const files = (dir) => readdirSync(dir).flatMap((name) => {
  const path = join(dir, name);
  return statSync(path).isDirectory() ? files(path) : [path];
});

/** What a search of `dir` found: `{ code, lines }`. */
export function check(dir) {
  const bundles = files(dir).filter((path) => /\.(hbc|js)$/.test(path));
  if (bundles.length === 0) return { code: 2, lines: [`INCONCLUSIVE: no .hbc or .js bundle under ${dir}`] };
  // latin1 keeps every byte: Hermes bytecode stores ASCII strings as they are.
  const text = bundles.map((path) => readFileSync(path).toString("latin1")).join("\n");
  const missing = EXPECTED.filter((word) => !text.includes(word));
  if (missing.length) return { code: 2, lines: [`INCONCLUSIVE: ${dir} lacks ${missing.map((w) => JSON.stringify(w)).join(", ")}, which every build has`] };
  const found = FORBIDDEN.filter((word) => text.includes(word));
  const where = bundles.map((path) => relative(dir, path)).join(", ");
  if (found.length) return { code: 1, lines: [`FAIL: the release bundle (${where}) contains the debug key sign-in: ${found.map((w) => JSON.stringify(w)).join(", ")}`] };
  return { code: 0, lines: [`OK: ${where} has none of ${FORBIDDEN.length} debug key sign-in words, and all ${EXPECTED.length} expected words`] };
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const flag = process.argv.indexOf("--bundle-dir");
  let dir = flag > 0 ? process.argv[flag + 1] : undefined;
  if (!dir) {
    dir = mkdtempSync(join(tmpdir(), "nexus-release-bundle-"));
    const app = join(dirname(fileURLToPath(import.meta.url)), "..");
    execFileSync("npx", ["--no-install", "expo", "export", "--platform", "android", "--output-dir", dir], {
      cwd: app,
      stdio: "inherit",
      env: { ...process.env, NODE_ENV: "production" },
    });
  }
  const { code, lines } = check(dir);
  for (const line of lines) console.log(line);
  process.exit(code);
}
