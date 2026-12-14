import { spokenText } from "@/voice-spoken";

/**
 * An answer cut into sentences as it streams, so the voice says the first one while the rest is still written. The
 * desktop's `voice/sentences.rs` does the same.
 *
 * A sentence ends at `.`, `!`, `?` or `…` (with any closing quote, bracket or emphasis) before a space, or at a line
 * break. A stop inside a number (3.5), after an abbreviation (e.g., Dr.), inside a URL or inside inline code does not
 * end one, nor does an ordered list's "1.". A sentence past `LONG_CLAUSE` characters ends at its next `;`, `:` or `,`.
 * A code block or a table is one piece, which the voice says as "The code is in the thread."
 */

/** A sentence this long with no end yet is cut at its next clause mark. */
export const LONG_CLAUSE = 200;

/** Words that end with a stop that does not end the sentence, lower case and without their stop. */
const ABBREVIATIONS = new Set(["e.g", "i.e", "dr", "mr", "mrs", "ms", "prof", "sr", "jr", "st", "vs", "fig", "approx", "inc", "ltd", "cf", "al", "no"]);

const STOPS = new Set([".", "!", "?", "…"]);
/** Marks that may close a sentence after its stop. */
const CLOSES = new Set([".", "!", "?", "…", '"', "'", "”", "’", ")", "]", "*", "_"]);
const space = (c: string | undefined) => c !== undefined && /\s/.test(c);

export interface Splitter {
  /** Adds the next piece of the answer; returns the sentences it completed, as written (Markdown). */
  push(delta: string): string[];
  /** The answer ended: returns what is left as the last sentences. */
  finish(): string[];
}

export function createSplitter(): Splitter {
  let rest = "";
  const cut = (end: boolean) => {
    const out: string[] = [];
    for (let at = nextEnd(rest, end); at !== undefined; at = nextEnd(rest, end)) {
      const piece = rest.slice(0, at).trim();
      if (piece) out.push(piece);
      rest = rest.slice(at);
      if (!rest) break;
    }
    return out;
  };
  return {
    push(delta) {
      rest += delta;
      return cut(false);
    },
    finish: () => cut(true),
  };
}

/** `text` cut into sentences at once. */
export function splitSentences(text: string): string[] {
  const splitter = createSplitter();
  return [...splitter.push(text), ...splitter.finish()];
}

/** One cut sentence as the voice says it: no Markdown, no stray emphasis or code marks. Empty when nothing is said. */
export function spokenSentence(piece: string): string {
  return spokenText(piece).replace(/[*`]/g, "").replace(/__/g, "").trim();
}

/** The index just after the first whole sentence or block of `text`; undefined while it is not whole yet. */
function nextEnd(text: string, end: boolean): number | undefined {
  if (!text) return undefined;
  const all = end ? text.length : undefined;
  const br = text.indexOf("\n");
  const complete = br !== -1;
  const line = complete ? text.slice(0, br) : text;
  if (!line.trim()) return complete ? line.length + 1 : all;
  const head = line.trimStart();
  if (head.startsWith("```") || head.startsWith("~~~")) return fenceEnd(text, head.slice(0, 3)) ?? all;
  if (head.startsWith("|")) return tableEnd(text) ?? all;
  const cut = proseEnd(line, complete);
  if (typeof cut === "number") return cut;
  if (cut === "wait") return all;
  return complete ? line.length + 1 : all;
}

/** The index after a code block's closing fence line, once it came. */
function fenceEnd(text: string, fence: string): number | undefined {
  let at = text.indexOf("\n") + 1;
  if (at === 0) return undefined;
  for (;;) {
    const br = text.indexOf("\n", at);
    const line = br === -1 ? text.slice(at) : text.slice(at, br);
    if (line.trimStart().startsWith(fence)) return br === -1 ? undefined : br + 1;
    if (br === -1) return undefined;
    at = br + 1;
  }
}

/** The index where a table's rows end: the start of the first line that is not a row, once it came. */
function tableEnd(text: string): number | undefined {
  let at = 0;
  for (;;) {
    const br = text.indexOf("\n", at);
    if (br === -1) {
      // The last line is still coming: a row, or not yet known.
      const head = text.slice(at).trimStart();
      return head && !head.startsWith("|") ? at : undefined;
    }
    if (!text.slice(at, br).trimStart().startsWith("|")) return at;
    at = br + 1;
  }
}

/** The first sentence end in one line of prose; "wait" when a stop ends what came and the next character tells. */
function proseEnd(line: string, complete: boolean): number | "wait" | undefined {
  let code = false;
  for (let k = 0; k < line.length; k++) {
    const c = line[k];
    if (c === "`") {
      code = !code;
      continue;
    }
    if (code) continue;
    if (STOPS.has(c)) {
      let j = k + 1;
      while (j < line.length && CLOSES.has(line[j])) j++;
      if (j >= line.length) return complete ? undefined : "wait";
      if (!space(line[j])) continue;
      if (c === "." && !endsSentence(line.slice(0, k), line.slice(j), complete)) continue;
      return j;
    }
    if ((c === ";" || c === ":" || c === ",") && k >= LONG_CLAUSE && space(line[k + 1])) return k + 1;
  }
  return undefined;
}

/** Whether a `.` after `before` ends the sentence, given what follows it (`after` starts with the space). */
function endsSentence(before: string, after: string, complete: boolean): boolean {
  // An ordered list's number: "1." at the line's start.
  if (/^\s*\d+$/.test(before)) return false;
  const word = before.split(/[\s([*_"“]/).pop() ?? "";
  if (isAbbreviation(word)) return false;
  // A lower-case word after the stop continues the sentence ("approx. five"); until it comes, only a whole line ends.
  const next = after.trimStart()[0];
  if (next === undefined) return complete;
  return !(next !== next.toUpperCase() && next === next.toLowerCase());
}

function isAbbreviation(word: string): boolean {
  const lower = word.toLowerCase();
  if (ABBREVIATIONS.has(lower)) return true;
  // An initial ("J.") or dotted letters ("U.S", "a.m").
  const parts = lower.split(".");
  return Boolean(lower) && parts.every((part) => /^\p{L}{1,2}$/u.test(part)) && (parts.length > 1 || [...lower].length === 1);
}
