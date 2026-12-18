import { afterEach, describe, expect, it } from "vitest";
import type { CataloguePlan } from "./api";
import { legacyPlanNames, planName, planOf, sellablePlan, setPlanNames } from "./plan";

const PREVIOUS = ["plus", "pro", "teams_plus", "teams_pro"];
// The catalogue while Gateway sells the previous list, and once it sells the new one.
const previousList = { version: "v3", legacy_names: {} };
const newList = { version: "v4", legacy_names: { plus: "Lite", pro: "Plus", teams_plus: "Teams Lite", teams_pro: "Teams Plus" } };

afterEach(() => setPlanNames({}));

describe("planName", () => {
  it("keeps each plan's own name while the catalogue renames nothing", () => {
    setPlanNames(legacyPlanNames(previousList));
    expect(PREVIOUS.map((key) => planName(key))).toEqual(["Plus", "Pro", "Teams Plus", "Teams Pro"]);
    expect(planOf(false, { plan: { plan: "pro", status: "active" } })).toEqual({ kind: "paid", name: "Pro" });
  });

  it("names a previous plan as the catalogue renames it", () => {
    setPlanNames(legacyPlanNames(newList));
    expect(PREVIOUS.map((key) => planName(key))).toEqual(["Lite", "Plus", "Teams Lite", "Teams Plus"]);
    expect(planOf(false, { plan: { plan: "pro", status: "active" } })).toEqual({ kind: "paid", name: "Plus" });
  });

  it("renames nothing before a catalogue answers", () => {
    expect(PREVIOUS.map((key) => planName(key))).toEqual(["Plus", "Pro", "Teams Plus", "Teams Pro"]);
  });

  it("reads a current plan key as its name", () => {
    setPlanNames(legacyPlanNames(newList));
    expect(["v4_lite", "v4_plus", "v4_pro", "v4_max", "v4_teams_max"].map((key) => planName(key))).toEqual(["Lite", "Plus", "Pro", "Max", "Teams Max"]);
  });

  it("keeps Free and unknown keys readable", () => {
    expect(planName("teams_free")).toBe("Teams Free");
    expect(planName("max_100")).toBe("Max 100");
    expect(planName("pro", newList.legacy_names)).toBe("Plus");
  });
});

describe("legacyPlanNames", () => {
  it("reads only names, and nothing from an answer that is not a catalogue", () => {
    expect(legacyPlanNames({ legacy_names: { plus: "Lite", pro: 3, teams_pro: "" } })).toEqual({ plus: "Lite" });
    expect([null, undefined, {}, { legacy_names: [] }, "oops"].map(legacyPlanNames)).toEqual([{}, {}, {}, {}, {}]);
  });
});

describe("sellablePlan", () => {
  const entry = (plan: string, includedHours?: number) => ({ plan, includedHours }) as CataloguePlan;

  it("offers current and previous plans with cloud hours, and no older plan", () => {
    expect(["plus", "teams_pro", "v4_lite", "v4_teams_max"].map((key) => sellablePlan(entry(key, 10)))).toEqual([true, true, true, true]);
    expect(sellablePlan(entry("v4_plus"))).toBe(false);
    expect(sellablePlan(entry("max_100", 10))).toBe(false);
  });
});
