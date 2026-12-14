/**
 * When each spoken word shows, so the caption reveals the answer word by word with the voice (the desktop's
 * `voice/reveal.rs`). A word is a run of text between spaces, counted the same way by the voice and the caption.
 *
 * The times come from the Gateway's word timings when it sends them. Otherwise the sentence's words are spread over
 * its audio's real duration by characters, and the player's position says how many have begun.
 */

/** One word's time in a sentence's audio, in seconds, as the Gateway sends it. */
export interface WordTime {
  text: string;
  start: number;
  end: number;
}

const wordsOf = (text: string) => text.split(/\s+/).filter(Boolean);

export const wordCount = (text: string) => wordsOf(text).length;

/** When each word of `text` starts, spread over `duration` seconds by its characters (a word and its space). */
export function spread(text: string, duration: number): number[] {
  const lengths = wordsOf(text).map((word) => [...word].length + 1);
  const total = lengths.reduce((sum, length) => sum + length, 0);
  if (!total) return [];
  let at = 0;
  return lengths.map((length) => {
    const start = (Math.max(0, duration) * at) / total;
    at += length;
    return start;
  });
}

/**
 * When each word of `text` starts, from the Gateway's `timings`. Its words may be cut differently ("64.50" as two):
 * each of ours takes the time of the one at the same share of the list. Undefined without timings.
 */
export function timed(text: string, timings: WordTime[]): number[] | undefined {
  const ours = wordCount(text);
  if (!timings.length || !ours) return undefined;
  return Array.from({ length: ours }, (_, k) => Math.max(0, timings[Math.floor((k * timings.length) / ours)].start));
}

/** How many words have begun at `time` seconds into the audio. */
export function begun(starts: number[], time: number): number {
  let count = 0;
  while (count < starts.length && starts[count] <= time) count++;
  return count;
}

/** `text` through the end of its `words`-th word: what has been said once that many words began. */
export function saidThrough(text: string, words: number): string {
  if (words <= 0) return "";
  const match = new RegExp(`^\\s*(?:\\S+\\s+){${words - 1}}\\S+`).exec(text);
  return match ? match[0].trimStart() : text.trim();
}

/** How many words of `text` begin at or before the UTF-16 offset `at` (the phone voice's boundary event). */
export function wordsThrough(text: string, at: number): number {
  let count = 0;
  let inWord = false;
  for (let i = 0; i < text.length; i++) {
    if (/\s/.test(text[i])) inWord = false;
    else if (!inWord) {
      inWord = true;
      if (i > at) break;
      count++;
    }
  }
  return count;
}

/** The caption split for display: the words before the one being said, and that word, which the view emphasizes. */
export function captionParts(shown: string): { before: string; current: string } {
  const match = /^([\s\S]*?)(\S+)\s*$/.exec(shown);
  return match ? { before: match[1], current: match[2] } : { before: shown, current: "" };
}
