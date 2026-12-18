import { withAlpha, type ColourTheme, type Colours } from "./colour-theme";
import type { Theme } from "./theme";

/**
 * The phone's colours that a colour theme sets, by Nexus UI token. Status, danger, attention, success, the route hues
 * and the marks keep Nexus's colours, so a red error and an amber wait keep their meaning under any theme.
 */
const FIELDS: readonly (readonly [token: string, keys: readonly (keyof Theme)[]])[] = [
  ["nx-bg", ["screen"]],
  ["nx-bg-subtle", ["grouped", "sidebar"]],
  ["nx-bg-raised", ["card", "glassSolid"]],
  ["nx-fg", ["foreground"]],
  ["nx-fg-muted", ["muted"]],
  ["nx-fg-faint", ["tertiary"]],
  ["nx-line", ["border", "borderSubtle", "separator", "glassBorder"]],
  ["nx-primary", ["primary"]],
  ["nx-on-primary", ["onPrimary"]],
  ["nx-fill-strong", ["fill", "userBubble", "rowPressed", "sidebarRow"]],
];

/** The glass over a screen: the screen's colour at the alpha Nexus's own glass has in each mode. */
const GLASS_ALPHA = { light: 0.92, dark: 0.9 } as const;

/** `base` in the theme's colours for its mode; `base` itself when the theme leaves that mode out. */
export function paint(base: Theme, theme: ColourTheme | undefined, dark: boolean): Theme {
  const colours: Colours | undefined = dark ? theme?.dark : theme?.light;
  if (!colours) return base;
  const painted: Theme = { ...base };
  for (const [token, keys] of FIELDS) {
    const colour = colours[token];
    if (colour) for (const key of keys) painted[key] = colour;
  }
  if (colours["nx-bg"]) painted.glass = withAlpha(colours["nx-bg"], dark ? GLASS_ALPHA.dark : GLASS_ALPHA.light);
  if (colours["nx-fg"]) {
    painted.selection = withAlpha(colours["nx-fg"], 0.2);
    painted.ripple = withAlpha(colours["nx-fg"], 0.1);
  }
  return painted;
}
