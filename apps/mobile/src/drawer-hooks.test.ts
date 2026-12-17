import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const src = dirname(fileURLToPath(import.meta.url));
const pages = join(src, "app", "(app)", "(main)");
// Its drawer hook runs only in the provider, which the drawer's own layout renders.
const ALLOWED = new Set(["screen-keyboard.tsx"]);

function files(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    return statSync(path).isDirectory() ? files(path) : /\.tsx?$/.test(name) ? [path] : [];
  });
}

function resolveImport(from: string, spec: string): string | undefined {
  const base = spec.startsWith("@/") ? join(src, spec.slice(2)) : spec.startsWith(".") ? resolve(dirname(from), spec) : undefined;
  if (!base) return undefined;
  return [base, `${base}.tsx`, `${base}.ts`, join(base, "index.tsx"), join(base, "index.ts")].find((path) => existsSync(path) && statSync(path).isFile());
}

describe("pages outside the drawer", () => {
  it("never reach a drawer hook, which throws outside a drawer navigator", () => {
    const seen = new Set<string>();
    const queue = files(pages);
    const offenders: string[] = [];
    while (queue.length > 0) {
      const file = queue.pop()!;
      if (seen.has(file)) continue;
      seen.add(file);
      const code = readFileSync(file, "utf8");
      const name = relative(src, file);
      if (!ALLOWED.has(name) && !file.endsWith(".test.ts") && /\buseDrawer(Status|Progress)\s*\(/.test(code)) offenders.push(name);
      for (const [, spec] of code.matchAll(/(?:from|import\()\s*["']([^"']+)["']/g)) {
        const next = resolveImport(file, spec);
        if (next) queue.push(next);
      }
    }
    expect(offenders).toEqual([]);
  });
});
