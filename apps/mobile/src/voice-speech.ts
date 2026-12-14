import type { VoiceSpeechRequest } from "@nexus/kit";
import type { WordTime } from "@/voice-reveal";

/**
 * One sentence of a voice answer as the Gateway says it (`POST /v1/chat/voice-speech`). The request asks for word
 * timings and carries the sentences around it, so the voice keeps one tone. The answer is JSON with base64 MP3 and the
 * timings, or, from a Gateway that predates them, the bare `audio/mpeg`.
 */

/** One sentence to say, and its neighbours. */
export interface SpeechAsk {
  text: string;
  previous?: string;
  next?: string;
}

/** One sentence said: its MP3 bytes, and its words' times when the Gateway sent them. */
export interface Speech {
  audio: Uint8Array;
  words: WordTime[];
}

export function speechBody(ask: SpeechAsk): VoiceSpeechRequest {
  return {
    text: ask.text,
    timestamps: true,
    ...(ask.previous ? { previous_text: ask.previous } : {}),
    ...(ask.next ? { next_text: ask.next } : {}),
  };
}

const ALPHABET = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/** Standard base64 to bytes; whitespace and padding are ignored. Throws on any other character. */
export function fromBase64(text: string): Uint8Array {
  const clean = text.replace(/[\s=]/g, "");
  const out = new Uint8Array(Math.floor((clean.length * 3) / 4));
  let bits = 0;
  let value = 0;
  let at = 0;
  for (const char of clean) {
    const digit = ALPHABET.indexOf(char);
    if (digit === -1) throw new Error("Not base64.");
    value = (value << 6) | digit;
    bits += 6;
    if (bits >= 8) {
      bits -= 8;
      out[at++] = (value >> bits) & 0xff;
    }
  }
  return out.subarray(0, at);
}

const wordTimeOf = (value: unknown): WordTime | undefined => {
  const word = value as Partial<Record<keyof WordTime, unknown>> | null;
  if (!word || typeof word.start !== "number" || !Number.isFinite(word.start)) return undefined;
  return { text: typeof word.text === "string" ? word.text : "", start: word.start, end: typeof word.end === "number" ? word.end : word.start };
};

/** The Gateway's answer as speech. Throws when JSON holds no audio. */
export function readSpeech(contentType: string, body: ArrayBuffer): Speech {
  if (!contentType.trim().toLowerCase().startsWith("application/json")) return { audio: new Uint8Array(body), words: [] };
  const json = JSON.parse(new TextDecoder().decode(body)) as { audio?: unknown; words?: unknown };
  if (typeof json.audio !== "string") throw new Error("The speech has no audio.");
  const words = Array.isArray(json.words) ? json.words.flatMap((word) => wordTimeOf(word) ?? []) : [];
  return { audio: fromBase64(json.audio), words };
}

/** The Gateway's answer to one speech request: its content type and body. A refusal rejects with its `status`. */
export type SendSpeech = (request: VoiceSpeechRequest, signal: AbortSignal) => Promise<{ contentType: string; body: ArrayBuffer }>;

/**
 * Fetches one sentence's speech. The Gateway's published contract takes `text` alone and refuses other fields. A
 * Gateway that answers the timed request with a 400 gets the plain `{ text }` request at once, and from then on.
 */
export function speechFetcher(send: SendSpeech): (ask: SpeechAsk, signal: AbortSignal) => Promise<Speech> {
  let plain = false;
  return async (ask, signal) => {
    if (!plain) {
      try {
        const said = await send(speechBody(ask), signal);
        return readSpeech(said.contentType, said.body);
      } catch (error) {
        if ((error as { status?: unknown } | null)?.status !== 400) throw error;
        plain = true;
      }
    }
    const said = await send({ text: ask.text }, signal);
    return readSpeech(said.contentType, said.body);
  };
}
