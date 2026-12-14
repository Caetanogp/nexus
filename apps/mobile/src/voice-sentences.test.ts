import { describe, expect, it } from "vitest";
import { createSplitter, LONG_CLAUSE, splitSentences, spokenSentence } from "./voice-sentences";

// Voice mode's sentence splitter: each sentence goes to the voice as soon as it is whole.

/** Streams `text` one character at a time and keeps what each push gave. */
function streamed(text: string) {
  const splitter = createSplitter();
  const out: string[] = [];
  for (const char of text) out.push(...splitter.push(char));
  return [...out, ...splitter.finish()];
}

describe("the sentence splitter", () => {
  it("gives a sentence as soon as the next one starts, and the rest at the end", () => {
    const splitter = createSplitter();
    expect(splitter.push("Booked. No")).toEqual(["Booked."]);
    expect(splitter.push("pa is at 7")).toEqual([]);
    expect(splitter.push(":30! Want it?")).toEqual(["Nopa is at 7:30!"]);
    expect(splitter.finish()).toEqual(["Want it?"]);
    expect(splitter.finish()).toEqual([]);
  });

  it("keeps numbers, abbreviations, initials, URLs and inline code whole", () => {
    const text = "It costs 3.5 dollars, e.g. at Dr. Who's place. J. R. R. Tolkien wrote it. See https://x.example/a.b?c=1. Run `a. b` now.";
    expect(splitSentences(text)).toEqual([
      "It costs 3.5 dollars, e.g. at Dr. Who's place.",
      "J. R. R. Tolkien wrote it.",
      "See https://x.example/a.b?c=1.",
      "Run `a. b` now.",
    ]);
  });

  it("cuts the same however the text streams", () => {
    const text = "One. Two, approx. three items.\nA line\n\n1. First item.\n2. Second.";
    expect(streamed(text)).toEqual(splitSentences(text));
    expect(splitSentences(text)).toEqual(["One.", "Two, approx. three items.", "A line", "1. First item.", "2. Second."]);
  });

  it("waits on a stop at the end of what came: the next character tells", () => {
    const splitter = createSplitter();
    expect(splitter.push("It is 3.")).toEqual([]);
    // A stop and a space: the next word's case tells whether the sentence ended.
    expect(splitter.push("5 km. ")).toEqual([]);
    expect(splitter.push("Then go approx.")).toEqual(["It is 3.5 km."]);
    // A lower-case word after the stop continues the sentence.
    expect(splitter.push(" five more.")).toEqual([]);
    expect(splitter.finish()).toEqual(["Then go approx. five more."]);
  });

  it("gives a code block or a table whole, once it closed", () => {
    const splitter = createSplitter();
    expect(splitter.push("Run this:\n```sh\nnpm ci. npm test\n")).toEqual(["Run this:"]);
    expect(splitter.push("```\n| a | b |\n|---|---|\n")).toEqual(["```sh\nnpm ci. npm test\n```"]);
    expect(splitter.push("| 1 | 2 |\nDone.")).toEqual(["| a | b |\n|---|---|\n| 1 | 2 |"]);
    expect(splitter.finish()).toEqual(["Done."]);
  });

  it("cuts a long sentence at a clause mark", () => {
    const long = `${"word ".repeat(LONG_CLAUSE / 5)}and more, then the rest`;
    const [first, rest] = splitSentences(long);
    expect(first.endsWith("and more,")).toBe(true);
    expect(rest).toBe("then the rest");
  });
});

describe("a sentence as the voice says it", () => {
  it("drops Markdown, code marks and links' addresses", () => {
    expect(spokenSentence("**Booked.**")).toBe("Booked.");
    expect(spokenSentence("Run `nexus keys add anthropic <key>` to fix it.")).toBe("Run nexus keys add anthropic <key> to fix it.");
    expect(spokenSentence("See [the guide](https://x.example/guide).")).toBe("See the guide.");
    expect(spokenSentence("Open https://www.nexus.example/settings now.")).toBe("Open nexus.example now.");
    expect(spokenSentence("```sh\nls\n```")).toBe("The code is in the thread.");
    expect(spokenSentence("| a |\n|---|\n| 1 |")).toBe("The table is in the thread.");
    expect(spokenSentence("## Next steps")).toBe("Next steps.");
    expect(spokenSentence("---")).toBe("");
  });
});
