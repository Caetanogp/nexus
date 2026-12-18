import type { AccountThemeEntry } from "@nexus/kit";

/**
 * A colour theme from the person's account, as the phone wears it: a light mode, a dark mode or both, each mapping
 * Nexus UI's colour tokens to `#rrggbb` or `#rrggbbaa`. Pure: no React Native here, so the tests run it as is.
 *
 * The account's copy is untrusted. A theme is worn only when every token is a known colour token, every value is a hex
 * colour, and every text colour keeps 4.5:1 on the surface it sits on. Anything else refuses the whole theme, and the
 * phone keeps Nexus's own colours. The desktop app checks a theme the same way.
 */

/** The id of Nexus's own look: no theme. */
export const NEXUS = "nexus";

/** The tokens a theme may set (Nexus UI's colour tokens). */
const TOKENS = new Set([
  "background", "foreground", "card", "card-foreground", "popover", "popover-foreground", "primary", "primary-foreground",
  "secondary", "secondary-foreground", "muted", "muted-foreground", "accent", "accent-foreground", "border", "input", "ring",
  "selection-background", "selection-foreground", "nx-frame", "nx-bg", "nx-bg-subtle", "nx-bg-sunken", "nx-bg-raised",
  "nx-code-well", "nx-terminal", "nx-terminal-text", "nx-fill", "nx-fill-strong", "nx-hover", "nx-control-fill",
  "nx-control-on", "nx-edge", "nx-edge-strong", "nx-line", "nx-line-strong", "nx-fg", "nx-fg-strong", "nx-fg-soft",
  "nx-fg-muted", "nx-fg-faint", "nx-icon", "nx-primary", "nx-on-primary", "nx-ring",
]);

/** Text over the surface it sits on: each pair needs 4.5:1 (WCAG 2.2 AA). */
const PAIRS: readonly (readonly [text: string, surface: string])[] = [
  ["foreground", "background"],
  ["nx-fg", "nx-bg"],
  ["nx-fg", "nx-bg-subtle"],
  ["card-foreground", "card"],
  ["popover-foreground", "popover"],
  ["nx-fg-muted", "nx-bg"],
  ["nx-on-primary", "nx-primary"],
  ["primary-foreground", "primary"],
];

const MIN_CONTRAST = 4.5;

/** Nexus's own value of each token in a pair, for a theme that sets only one side: `[light, dark]`. */
const DEFAULTS: Record<string, readonly [string, string]> = {
  foreground: ["#1c1c1e", "#ececec"],
  "card-foreground": ["#1c1c1e", "#ececec"],
  "popover-foreground": ["#1c1c1e", "#ececec"],
  "nx-fg": ["#1c1c1e", "#ececec"],
  background: ["#fbfbfc", "#18181a"],
  "nx-bg": ["#fbfbfc", "#18181a"],
  card: ["#ffffff", "#212123"],
  popover: ["#ffffff", "#212123"],
  "nx-bg-subtle": ["#f2f2f4", "#1c1c1e"],
  "nx-fg-muted": ["#5c5c60", "#a1a1a6"],
  primary: ["#000000", "#ffffff"],
  "nx-primary": ["#000000", "#ffffff"],
  "primary-foreground": ["#fbfbfc", "#18181a"],
  "nx-on-primary": ["#fbfbfc", "#18181a"],
};

/** One mode's colours, by token. */
export type Colours = Readonly<Record<string, string>>;

/** A theme the phone can wear. */
export interface ColourTheme {
  light?: Colours;
  dark?: Colours;
}

type Rgba = { r: number; g: number; b: number; a: number };

/** `#rrggbb` or `#rrggbbaa`, in any case. */
export function parseHex(text: unknown): Rgba | undefined {
  if (typeof text !== "string" || !/^#([0-9a-f]{6}|[0-9a-f]{8})$/i.test(text)) return undefined;
  const byte = (at: number) => parseInt(text.slice(at, at + 2), 16) / 255;
  return { r: byte(1), g: byte(3), b: byte(5), a: text.length === 9 ? byte(7) : 1 };
}

const over = (top: Rgba, base: Rgba): Rgba => ({
  r: top.r * top.a + base.r * (1 - top.a),
  g: top.g * top.a + base.g * (1 - top.a),
  b: top.b * top.a + base.b * (1 - top.a),
  a: 1,
});

const luminance = ({ r, g, b }: Rgba) => {
  const channel = (c: number) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
  return 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b);
};

const contrast = (a: Rgba, b: Rgba) => {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
};

/** One mode from untrusted JSON: known tokens and hex colours only, and every text pair readable. */
function mode(value: unknown, dark: boolean): Colours | undefined {
  if (typeof value !== "object" || value === null || Array.isArray(value)) return undefined;
  const entries = Object.entries(value);
  if (entries.length === 0) return undefined;
  if (!entries.every(([token, colour]) => TOKENS.has(token) && parseHex(colour))) return undefined;
  const colours = Object.fromEntries(entries.map(([token, colour]) => [token, (colour as string).toLowerCase()]));
  const side = dark ? 1 : 0;
  const base = parseHex(DEFAULTS["nx-bg"][side])!;
  const resolved = (token: string) => over(parseHex(colours[token] ?? DEFAULTS[token]?.[side] ?? "#000000")!, base);
  return PAIRS.every(([text, surface]) => contrast(resolved(text), resolved(surface)) >= MIN_CONTRAST) ? colours : undefined;
}

/** A theme from untrusted JSON (`{ light?, dark? }`), or `undefined` when any part of it is not a readable theme. */
export function parseTheme(value: unknown): ColourTheme | undefined {
  if (typeof value !== "object" || value === null || Array.isArray(value)) return undefined;
  const raw = value as Record<string, unknown>;
  const read = (key: "light" | "dark") => (raw[key] == null ? null : mode(raw[key], key === "dark"));
  const light = read("light");
  const dark = read("dark");
  if (light === undefined || dark === undefined || (!light && !dark)) return undefined;
  return { ...(light ? { light } : {}), ...(dark ? { dark } : {}) };
}

/** Nexus UI's palette of a built-in, laid on the tokens the phone paints. */
const look = ([main, panel, surface, fg, muted, faint, line, focus, primary, on, chip, hover]: readonly string[]): Colours => ({
  "nx-bg": main, "nx-bg-subtle": panel, "nx-bg-raised": surface, popover: surface, "nx-control-fill": surface,
  "nx-fg": fg, "nx-fg-strong": fg, "nx-fg-muted": muted, "nx-fg-faint": faint, "nx-line": line, "nx-ring": focus,
  "nx-primary": primary, "nx-on-primary": on, "nx-control-on": chip, "nx-fill-strong": chip, "nx-hover": hover,
});

/** The themes that ship with Nexus besides its own look, by the ids the account keeps. */
export const BUILT_INS: readonly { id: string; name: string; theme: ColourTheme }[] = [
  {
    id: "graphite",
    name: "Graphite",
    theme: { dark: look(["#22211f", "#252423", "#2c2b29", "#dad7d2", "#a8a49e", "#8c8882", "#3a3835", "#8c8882", "#dad7d2", "#1e1d1c", "#34322f", "#302e2c"]) },
  },
  {
    id: "paper",
    name: "Paper",
    theme: { light: look(["#f7f4ee", "#f4f1eb", "#fbf9f5", "#26231f", "#5e5850", "#6f685e", "#ddd7cc", "#6f685e", "#26231f", "#fbf9f5", "#e9e4da", "#ece7df"]) },
  },
  {
    id: "harbor",
    name: "Harbor",
    theme: { dark: look(["#121b25", "#141e29", "#1a2633", "#d5dee8", "#9aabbd", "#8597ab", "#243243", "#8db4da", "#8db4da", "#0f1720", "#213042", "#1e2c3c"]) },
  },
];

/** An imported theme's id, as Nexus UI makes it: `custom-` and 1 to 48 of `a-z`, `0-9` and `-`. */
const isCustomId = (id: string) => /^custom-[a-z0-9-]{1,48}$/.test(id);

/** The theme `selected` names: a built-in, one of `imported` that checks out, or `undefined` for Nexus's look. */
export function themeOf(selected: string, imported: readonly AccountThemeEntry[]): ColourTheme | undefined {
  if (selected === NEXUS) return undefined;
  const builtIn = BUILT_INS.find((one) => one.id === selected);
  if (builtIn) return builtIn.theme;
  if (!isCustomId(selected)) return undefined;
  return parseTheme(imported.find((entry) => entry.id === selected)?.theme);
}

/** The name an imported theme gives itself, else a plain one. */
export function nameOf(entry: AccountThemeEntry): string {
  const name = (entry.theme as { name?: unknown } | null)?.name;
  return typeof name === "string" && name.trim() ? name.trim().slice(0, 40) : "Imported theme";
}

/** `#rrggbb` at `alpha`, as React Native's `rgba()`. */
export function withAlpha(hex: string, alpha: number): string {
  const { r, g, b } = parseHex(hex) ?? { r: 0, g: 0, b: 0 };
  const to = (c: number) => Math.round(c * 255);
  return `rgba(${to(r)},${to(g)},${to(b)},${alpha})`;
}
