/**
 * The colour theme and layout rules every Nexus app follows (crates/nexus-theme-rules), for JavaScript: the very Rust
 * the desktop runs, built to WebAssembly into this folder by packages/kit/scripts/build-theme-rules.mjs. The module is
 * inlined (bytes.ts), so it loads the same in a browser, a bundler and Node, with no file to serve.
 *
 * Not for the phone app yet: Hermes runs no WebAssembly.
 *
 *   const rules = await loadThemeRules();
 *   const checked = rules.check("account_theme", theme);
 *   if (!checked.ok) show(checked.code, checked.at);
 */
import init, { check as checkJson, contrast as contrastOf } from "./glue.js";
import { WASM_BASE64 } from "./bytes";

/** What to check: a theme with the account's or a catalog manifest's token set, a layout, or the account's choice. */
export type ThemeRulesKind = "account_theme" | "catalog_manifest" | "layout" | "account";

/** One refusal: a stable code (see `Refusal` in crates/nexus-theme-rules) and where it applies (`dark.nx-bg`). */
export type ThemeRulesProblem = { code: string; at: string };

/** A refused input: the first refusal's `code` and `at`, then every refusal (`codes`, `refusals`). */
export type ThemeRulesRefusal = { ok: false; code: string; at: string; codes: string[]; refusals: ThemeRulesProblem[] };

/** An accepted input, with the fields its kind answers (crates/nexus-theme-rules-wasm/src/lib.rs). */
export type ThemeRulesAccepted = { ok: true } & Record<string, unknown>;

export type ThemeRulesAnswer = ThemeRulesAccepted | ThemeRulesRefusal;

export interface ThemeRules {
  /** `input` checked as `kind`. */
  check(kind: ThemeRulesKind, input: unknown): ThemeRulesAnswer;
  /** WCAG contrast of two colours, in any syntax the rules read, or `NaN` when either is not one. */
  contrast(a: string, b: string): number;
}

function bytes(): Uint8Array {
  const text = atob(WASM_BASE64);
  const out = new Uint8Array(text.length);
  for (let i = 0; i < text.length; i++) out[i] = text.charCodeAt(i);
  return out;
}

let loading: Promise<ThemeRules> | undefined;

/** The rules, once their WebAssembly has loaded (once per page or process). */
export function loadThemeRules(): Promise<ThemeRules> {
  loading ??= init({ module_or_path: bytes() }).then(() => ({
    check: (kind, input) => JSON.parse(checkJson(kind, JSON.stringify(input) ?? "null")) as ThemeRulesAnswer,
    contrast: (a, b) => contrastOf(a, b),
  }));
  return loading;
}
