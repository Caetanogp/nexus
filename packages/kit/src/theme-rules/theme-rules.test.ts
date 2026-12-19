// The parity proof: every case in crates/nexus-theme-rules/fixtures, run through the WebAssembly build, answers what
// the Rust test (crates/nexus-theme-rules/tests/fixtures.rs) says it must.
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { loadThemeRules, type ThemeRulesKind } from "./index";

type Case = { name: string; input: unknown; expect: { ok: boolean; code?: string } & Record<string, unknown> };
type Suite = { suite: ThemeRulesKind; cases: Case[] };

const FIXTURES = fileURLToPath(new URL("../../../../crates/nexus-theme-rules/fixtures/", import.meta.url));
const suites: Suite[] = readdirSync(FIXTURES)
  .filter((name) => name.endsWith(".json"))
  .sort()
  .map((name) => JSON.parse(readFileSync(join(FIXTURES, name), "utf8")) as Suite);

describe("the theme rules through WebAssembly", () => {
  it("runs at least the cases the Rust test runs", () => {
    expect(suites.reduce((sum, suite) => sum + suite.cases.length, 0)).toBeGreaterThanOrEqual(60);
  });

  for (const suite of suites) {
    for (const fixture of suite.cases) {
      it(`${suite.suite}: ${fixture.name}`, async () => {
        const rules = await loadThemeRules();
        const got = rules.check(suite.suite, fixture.input);
        if (fixture.expect.ok) {
          expect(got.ok, JSON.stringify(got)).toBe(true);
          for (const [field, want] of Object.entries(fixture.expect)) {
            if (field !== "ok") expect((got as Record<string, unknown>)[field], field).toEqual(want);
          }
        } else {
          expect(got.ok, JSON.stringify(got)).toBe(false);
          if (got.ok) return;
          expect(got.code).toBe(fixture.expect.code);
          // `codes`: every refusal, in any order.
          const codes = fixture.expect.codes as string[] | undefined;
          if (codes) expect([...got.codes].sort()).toEqual([...codes].sort());
        }
      });
    }
  }

  it("answers contrast as WCAG does", async () => {
    const rules = await loadThemeRules();
    expect(rules.contrast("#000000", "#ffffff")).toBeCloseTo(21, 5);
    expect(rules.contrast("no colour", "#ffffff")).toBeNaN();
  });

  it("refuses text that is not JSON, and a kind it does not know", async () => {
    const rules = await loadThemeRules();
    expect(rules.check("layout" as ThemeRulesKind, undefined)).toMatchObject({ ok: false });
    expect(rules.check("radio" as ThemeRulesKind, {})).toMatchObject({ ok: false, code: "unknown_kind", at: "radio", codes: ["unknown_kind"] });
  });
});
