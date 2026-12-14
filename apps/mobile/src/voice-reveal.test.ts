import { describe, expect, it } from "vitest";
import { begun, captionParts, saidThrough, spread, timed, wordsThrough, type WordTime } from "./voice-reveal";

// The caption shows only the words the voice has begun, in time with the audio.

const close = (actual: number[], expected: number[]) => actual.forEach((value, i) => expect(value).toBeCloseTo(expected[i], 9));

describe("the reveal", () => {
  it("spreads a bare MP3's words over its real duration by characters, on the player's clock", () => {
    // "I" (2 with its space), "booked" (7), "it." (4): 13 in all, over 1.3 s.
    const starts = spread("I booked it.", 1.3);
    close(starts, [0, 0.2, 0.9]);
    expect(begun(starts, 0)).toBe(1);
    expect(begun(starts, 0.19)).toBe(1);
    expect(begun(starts, 0.2)).toBe(2);
    expect(begun(starts, 1.3)).toBe(3);
    expect(spread("   ", 1)).toEqual([]);
  });

  it("follows the Gateway's word timings, even when it cuts words differently", () => {
    const timing = (start: number): WordTime => ({ text: "", start, end: start + 0.1 });
    const starts = timed("Sure, it is.", [timing(0.05), timing(0.4), timing(0.7)])!;
    expect(starts).toEqual([0.05, 0.4, 0.7]);
    expect(begun(starts, 0), "the first word shows when it is said").toBe(0);
    expect(begun(starts, 0.5)).toBe(2);
    // "64.50" as two words: ours take the time at the same share.
    expect(timed("About 64.50 dollars.", [timing(0), timing(0.3), timing(0.5), timing(0.9)])).toEqual([0, 0.3, 0.5]);
    expect(timed("Hi.", [])).toBeUndefined();
  });

  it("ends the caption at the word being said, which the view emphasizes", () => {
    const text = "One  two three.";
    expect(saidThrough(text, 0)).toBe("");
    expect(saidThrough(text, 2)).toBe("One  two");
    expect(saidThrough(text, 3)).toBe(text);
    expect(saidThrough(text, 9), "past the end, all of it").toBe(text);
    expect(captionParts("One  two")).toEqual({ before: "One  ", current: "two" });
    expect(captionParts("")).toEqual({ before: "", current: "" });
  });

  it("counts the phone voice's words from its boundary events", () => {
    const text = "Héllo there, you.";
    expect(wordsThrough(text, 0)).toBe(1);
    expect(wordsThrough(text, 6)).toBe(2);
    expect(wordsThrough(text, 100)).toBe(3);
  });
});
