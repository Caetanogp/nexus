import { describe, expect, it } from "vitest";
import type { SpeakEvents, Speaker } from "@/voice";
import type { WordTime } from "@/voice-reveal";
import type { Speech, SpeechAsk } from "@/voice-speech";
import { AHEAD, gatewaySpeaker, type Sound } from "./voice-gateway";

// The phone's Gateway voice: sentences fetched ahead in order, played back to back, the caption on the player's clock,
// and the phone's voice when the Gateway has none.

/** Lets the speaker's promises run. */
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

class FakeSound implements Sound {
  playing = false;
  stopped = false;
  finished = false;
  duration = 0;
  position = 0;
  constructor(readonly id: number) {}
  play() {
    this.playing = true;
  }
  stop() {
    this.stopped = true;
    this.finished = true;
  }
}

function harness(options: { phoneOnly?: boolean } = {}) {
  const asked: { ask: SpeechAsk; signal: AbortSignal; answer: (speech: Speech) => void; refuse: (status: number) => void }[] = [];
  const sounds: FakeSound[] = [];
  const phone: string[] = [];
  let phoneEvents: SpeakEvents | undefined;
  const fallback: Speaker = {
    speak: (text, events) => {
      phone.push(`speak:${text}`);
      phoneEvents = events;
    },
    more: (text) => phone.push(`more:${text}`),
    close: () => {
      phone.push("close");
      phoneEvents?.done();
    },
    stop: () => phone.push("stop"),
  };
  let tick: () => void = () => undefined;
  const speaker = gatewaySpeaker({
    say: (ask, signal) =>
      new Promise<Speech>((resolve, reject) => {
        asked.push({
          ask,
          signal,
          answer: resolve,
          refuse: (status) => reject(Object.assign(new Error("refused"), { status })),
        });
      }),
    load: (audio) => {
      const sound = new FakeSound(audio[0]);
      sounds.push(sound);
      return sound;
    },
    fallback,
    every: (_ms, run) => {
      tick = run;
      return () => (tick = () => undefined);
    },
  });
  const heard = { words: [] as number[], done: 0 };
  const events: SpeakEvents = { words: (count) => heard.words.push(count), done: () => (heard.done += 1) };
  const speech = (id: number, words: WordTime[] = []): Speech => ({ audio: new Uint8Array([id]), words });
  if (options.phoneOnly) {
    // A first answer the Gateway refuses with 503 leaves the phone's voice for the call.
    speaker.speak("Hi.", { words: () => undefined, done: () => undefined });
  }
  return { speaker, asked, sounds, phone, heard, events, speech, tick: () => tick(), settle };
}

describe("gatewaySpeaker on the phone", () => {
  it("fetches the first sentence at once and at most two ahead, each with the sentences around it", async () => {
    const h = harness();
    h.speaker.speak("One. Two. Three.", h.events);
    h.speaker.more("Four.");
    await h.settle();
    expect(AHEAD).toBe(2);
    expect(h.asked.map((one) => one.ask)).toEqual([
      { text: "One.", previous: undefined, next: "Two." },
      { text: "Two.", previous: "One.", next: "Three." },
    ]);
    h.asked[0].answer(h.speech(1));
    await h.settle();
    expect(h.sounds[0].playing, "sentence 1 plays as soon as it came").toBe(true);
    expect(h.asked.map((one) => one.ask.text), "a slot freed fetches the next in order").toEqual(["One.", "Two.", "Three."]);
    expect(h.asked[2].ask).toEqual({ text: "Three.", previous: "Two.", next: "Four." });
  });

  it("plays back to back: the next sentence waits loaded and starts as the one playing ends", async () => {
    const h = harness();
    h.speaker.speak("One. Two.", h.events);
    await h.settle();
    h.asked[0].answer(h.speech(1));
    h.asked[1].answer(h.speech(2));
    await h.settle();
    const [first, second] = h.sounds;
    expect(first.playing && !second.playing).toBe(true);
    first.duration = 1;
    first.position = 0.5;
    h.tick();
    expect(second.playing).toBe(false);
    first.position = 0.97;
    h.tick();
    expect(second.playing, "no gap: it starts in the last moment of the one before").toBe(true);
    h.speaker.close();
    first.finished = true;
    second.finished = true;
    h.tick();
    expect(h.heard.done).toBe(1);
  });

  it("reveals words on the player's clock: the Gateway's timings, else spread over the audio's duration", async () => {
    const h = harness();
    h.speaker.speak("Sure, it is. I booked it.", h.events);
    await h.settle();
    h.asked[0].answer(h.speech(1, [{ text: "Sure,", start: 0.1, end: 0.3 }, { text: "it", start: 0.4, end: 0.5 }, { text: "is.", start: 0.6, end: 0.8 }]));
    await h.settle();
    const [timedSound] = h.sounds;
    timedSound.duration = 1;
    h.tick();
    expect(h.heard.words.at(-1), "no word shows before it is said").toBe(0);
    timedSound.position = 0.45;
    h.tick();
    expect(h.heard.words.at(-1)).toBe(2);
    timedSound.finished = true;
    h.asked[1].answer(h.speech(2));
    await h.settle();
    const bare = h.sounds[1];
    // A bare MP3: "I" (2), "booked" (7), "it." (4) over 1.3 s.
    bare.duration = 1.3;
    bare.position = 0.25;
    h.tick();
    expect(h.heard.words.at(-1)).toBe(3 + 2);
    h.speaker.close();
    bare.finished = true;
    h.tick();
    expect(h.heard.words.at(-1)).toBe(6);
    expect(h.heard.done).toBe(1);
  });

  it("waits for close before it is done, however fast the sentences play", async () => {
    const h = harness();
    h.speaker.speak("One.", h.events);
    await h.settle();
    h.asked[0].answer(h.speech(1));
    await h.settle();
    h.sounds[0].finished = true;
    h.tick();
    expect(h.heard.done, "more may still stream").toBe(0);
    h.speaker.more("Two.");
    await h.settle();
    expect(h.asked[1].ask).toEqual({ text: "Two.", previous: "One.", next: undefined });
    h.speaker.close();
    h.asked[1].answer(h.speech(2));
    await h.settle();
    h.sounds[1].finished = true;
    h.tick();
    expect(h.heard.done).toBe(1);
  });

  it("talking over Nexus stops the audio, cancels the fetches and drops the queue; it never finishes", async () => {
    const h = harness();
    h.speaker.speak("One. Two. Three.", h.events);
    await h.settle();
    h.asked[0].answer(h.speech(1));
    await h.settle();
    h.speaker.stop();
    expect(h.sounds[0].stopped).toBe(true);
    expect(h.asked.every((one) => one.signal.aborted)).toBe(true);
    h.asked[1].answer(h.speech(2));
    h.speaker.more("Four.");
    h.speaker.close();
    await h.settle();
    h.tick();
    expect(h.sounds).toHaveLength(1);
    expect(h.asked.map((one) => one.ask.text)).toEqual(["One.", "Two.", "Three."]);
    expect(h.heard.done).toBe(0);
    expect(h.phone).toContain("stop");
  });

  it("says the rest with the phone's voice when the Gateway has none, and keeps doing so", async () => {
    const h = harness();
    h.speaker.speak("One. Two. Three.", h.events);
    await h.settle();
    h.asked[0].refuse(503);
    await h.settle();
    expect(h.phone).toContain("speak:One. Two. Three.");
    h.speaker.more("Four.");
    expect(h.phone.at(-1)).toBe("more:Four.");
    h.speaker.close();
    expect(h.heard.done).toBe(1);

    const later = h.asked.length;
    h.speaker.speak("Next answer.", h.events);
    await h.settle();
    expect(h.asked).toHaveLength(later);
    expect(h.phone.at(-1)).toBe("speak:Next answer.");
  });

  it("after a passing failure, says the rest of this answer with the phone's voice, then tries the Gateway again", async () => {
    const h = harness();
    h.speaker.speak("One. Two.", h.events);
    await h.settle();
    h.asked[0].answer(h.speech(1));
    h.asked[1].refuse(502);
    await h.settle();
    expect(h.phone.some((call) => call.startsWith("speak:")), "the playing sentence ends first").toBe(false);
    h.sounds[0].finished = true;
    h.tick();
    expect(h.phone.at(-1)).toBe("speak:Two.");
    h.speaker.close();
    expect(h.heard.done).toBe(1);
    h.speaker.speak("Again.", h.events);
    await h.settle();
    expect(h.asked.at(-1)?.ask.text).toBe("Again.");
  });
});
