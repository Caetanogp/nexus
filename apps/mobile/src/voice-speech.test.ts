import { describe, expect, it } from "vitest";
import { fromBase64, readSpeech, speechBody, speechFetcher, type SendSpeech } from "./voice-speech";

// One sentence's speech from the Gateway: the request, and both answers it may send.

const bytes = (text: string) => new TextEncoder().encode(text).buffer as ArrayBuffer;

describe("the Gateway's speech", () => {
  it("asks for word timings, with the sentences around this one", () => {
    expect(speechBody({ text: "Two.", previous: "One.", next: "Three." })).toEqual({ text: "Two.", timestamps: true, previous_text: "One.", next_text: "Three." });
    expect(speechBody({ text: "Only." })).toEqual({ text: "Only.", timestamps: true });
  });

  it("reads JSON with base64 MP3 and word timings", () => {
    const body = JSON.stringify({ audio: "SUQzBA==", content_type: "audio/mpeg", words: [{ text: "Hi", start: 0.1, end: 0.3 }, { start: "bad" }] });
    const speech = readSpeech("application/json; charset=utf-8", bytes(body));
    expect([...speech.audio]).toEqual([0x49, 0x44, 0x33, 0x04]);
    expect(speech.words).toEqual([{ text: "Hi", start: 0.1, end: 0.3 }]);
  });

  it("reads today's plain audio/mpeg as it is, with no timings", () => {
    const speech = readSpeech("audio/mpeg", new Uint8Array([1, 2, 3]).buffer);
    expect([...speech.audio]).toEqual([1, 2, 3]);
    expect(speech.words).toEqual([]);
  });

  it("refuses JSON without audio", () => {
    expect(() => readSpeech("application/json", bytes("{}"))).toThrow();
  });

  it("decodes base64 as the platform does", () => {
    const text = "Nexus says hello: ünïcode!";
    const encoded = Buffer.from(text).toString("base64");
    expect(new TextDecoder().decode(fromBase64(encoded))).toBe(text);
    expect(() => fromBase64("not*base64")).toThrow();
  });

  it("asks a Gateway that refuses the timed request with the plain text, and keeps doing so", async () => {
    const sent: unknown[] = [];
    const mp3 = { contentType: "audio/mpeg", body: new Uint8Array([7]).buffer };
    const send: SendSpeech = async (request) => {
      sent.push(request);
      if ("timestamps" in request) throw Object.assign(new Error("invalid_voice_speech"), { status: 400 });
      return mp3;
    };
    const say = speechFetcher(send);
    const signal = new AbortController().signal;
    expect([...(await say({ text: "One.", next: "Two." }, signal)).audio]).toEqual([7]);
    await say({ text: "Two.", previous: "One." }, signal);
    expect(sent).toEqual([{ text: "One.", timestamps: true, next_text: "Two." }, { text: "One." }, { text: "Two." }]);
  });

  it("passes any other refusal on, so the phone's voice takes over", async () => {
    const say = speechFetcher(async () => {
      throw Object.assign(new Error("voice_speech_not_configured"), { status: 503 });
    });
    await expect(say({ text: "One." }, new AbortController().signal)).rejects.toMatchObject({ status: 503 });
  });
});
