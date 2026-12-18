import { describe, expect, it } from "vitest";
import { BUILT_INS, parseTheme, themeOf } from "./colour-theme";

describe("an account theme", () => {
  it("keeps known tokens and hex colours, in both modes", () => {
    expect(parseTheme({ name: "Dusk", dark: { "nx-bg": "#101418", "nx-fg": "#E6E6E6", "nx-line": "#ffffff14" } })).toEqual({
      dark: { "nx-bg": "#101418", "nx-fg": "#e6e6e6", "nx-line": "#ffffff14" },
    });
  });

  it("is refused whole when any part is not a colour on a known token", () => {
    for (const theme of [
      { dark: { "nx-bg": "url(https://x.test/a.png)" } },
      { dark: { "nx-bg": "#000000; background: red" } },
      { dark: { "font-family": "#000000" } },
      { light: { "nx-bg": "#ffffff" }, dark: "#000000" },
      { dark: {} },
      {},
    ]) {
      expect(parseTheme(theme), JSON.stringify(theme)).toBeUndefined();
    }
  });

  it("is refused when its text does not reach 4.5:1 on its surface", () => {
    expect(parseTheme({ dark: { "nx-bg": "#777777", "nx-fg": "#808080" } })).toBeUndefined();
  });

  it("is checked against Nexus's own colour for the side of a pair it leaves out", () => {
    // Dark text on Nexus's own dark page: unreadable, though the theme sets only the text.
    expect(parseTheme({ dark: { "nx-fg": "#202020" } })).toBeUndefined();
  });
});

describe("the account's choice", () => {
  it("names a built-in, an imported theme that checks out, or Nexus's look", () => {
    const imported = [
      { id: "custom-dusk", theme: { dark: { "nx-bg": "#101418", "nx-fg": "#e6e6e6" } } },
      { id: "custom-mud", theme: { dark: { "nx-bg": "#777777", "nx-fg": "#808080" } } },
    ];
    expect(themeOf("harbor", imported)?.dark?.["nx-bg"]).toBe("#121b25");
    expect(themeOf("custom-dusk", imported)?.dark?.["nx-bg"]).toBe("#101418");
    expect(themeOf("custom-mud", imported)).toBeUndefined();
    expect(themeOf("nexus", imported)).toBeUndefined();
    expect(themeOf("evil", [{ id: "evil", theme: { dark: { "nx-bg": "#101418", "nx-fg": "#e6e6e6" } } }])).toBeUndefined();
  });

  it("finds every built-in readable by the same check as an imported theme", () => {
    for (const { id, theme } of BUILT_INS) expect(parseTheme(theme), id).toBeDefined();
  });
});
