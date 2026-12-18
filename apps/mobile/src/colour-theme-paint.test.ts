import { expect, it } from "vitest";
import { BUILT_INS } from "./colour-theme";
import { paint } from "./colour-theme-paint";

// A base with every key the paint can touch, plus the ones it must leave.
const base = {
  screen: "#fbfbfc", grouped: "#f2f2f4", sidebar: "#f2f2f4", card: "#ffffff", glassSolid: "#f2f2f4", foreground: "#1c1c1e",
  muted: "#5c5c60", tertiary: "#6e6e73", border: "#dcdcdf", borderSubtle: "#dcdcdf", separator: "#dcdcdf",
  glassBorder: "#dcdcdf", primary: "#000000", onPrimary: "#ffffff", fill: "#e6e6e8", userBubble: "#e6e6e8",
  rowPressed: "#e6e6e8", sidebarRow: "#e6e6e8", glass: "rgba(251,251,252,0.92)", selection: "rgba(28,28,30,0.2)",
  ripple: "rgba(28,28,30,0.1)", danger: "#b63132", attention: "#9c570a", success: "#30d158", waiting: "#c79a00",
  working: "#1d8fcb", needsYou: "#b07800", mark: "#c79a00",
} as unknown as Parameters<typeof paint>[0];

const harbor = BUILT_INS.find((one) => one.id === "harbor")!.theme;

it("paints surfaces, text, lines and the primary in the theme's mode, and derives the glass from its page", () => {
  const dark = paint(base, harbor, true);
  expect([dark.screen, dark.grouped, dark.card, dark.foreground, dark.border, dark.primary, dark.fill]).toEqual([
    "#121b25", "#141e29", "#1a2633", "#d5dee8", "#243243", "#8db4da", "#213042",
  ]);
  expect(dark.glass).toBe("rgba(18,27,37,0.9)");
});

it("keeps every status colour, so an error and a wait keep their meaning", () => {
  const dark = paint(base, harbor, true);
  for (const key of ["danger", "attention", "success", "waiting", "working", "needsYou", "mark"] as const) {
    expect(dark[key], key).toBe(base[key]);
  }
});

it("leaves a mode the theme does not have as Nexus's", () => {
  expect(paint(base, harbor, false)).toBe(base);
});
