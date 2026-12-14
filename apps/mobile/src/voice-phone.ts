import { setAudioModeAsync } from "expo-audio";
import * as Speech from "expo-speech";
import { Platform } from "react-native";
import { speechChunks } from "@/answer-text";
import { bestVoice, SPEAKING_AUDIO, voiceForTone, VOICES, type Speaker } from "@/voice";
import { wordCount, wordsThrough } from "@/voice-reveal";

/** The phone's language, for the recognizer and the voice. */
export const LANGUAGE = Intl.DateTimeFormat().resolvedOptions().locale || "en-US";

/** The phone's voices, read once: iOS names its best one; Android picks its own. */
let voices: Promise<string | undefined> | undefined;
const phoneVoice = () =>
  (voices ??= Platform.OS === "ios" ? Speech.getAvailableVoicesAsync().then((all) => bestVoice(all, LANGUAGE), () => undefined) : Promise.resolve(undefined));

/**
 * The phone's own voice at the tone's pitch and rate: the fallback when the Gateway has no voice. Each piece queues on
 * the phone's speech engine as it comes, and its word events move the caption. On iOS it speaks in the app's own
 * audio session, set to playback first (`SPEAKING_AUDIO`), so the silent switch does not mute it. Android speaks on the
 * media stream, so its media volume sets it.
 */
export function phoneSpeaker(tone: string | null | undefined): Speaker {
  const { pitch, rate } = VOICES[voiceForTone(tone)];
  let speaking = 0;
  let more: (text: string) => void = () => undefined;
  let close: () => void = () => undefined;
  return {
    speak(text, events) {
      const mine = ++speaking;
      const ours = () => mine === speaking;
      let open = true;
      let pending = 0;
      let given = 0;
      let voice: string | undefined;
      let ready = false;
      const waiting: string[] = [text];
      const settle = () => {
        if (ours() && ready && !open && !pending) events.done();
      };
      const say = (piece: string) => {
        for (const chunk of speechChunks(piece, Speech.maxSpeechInputLength)) {
          const base = given;
          const words = wordCount(chunk);
          given += words;
          pending += 1;
          const ended = () => {
            if (!ours()) return;
            pending -= 1;
            events.words(base + words);
            settle();
          };
          Speech.speak(chunk, {
            language: LANGUAGE,
            voice,
            pitch,
            rate,
            useApplicationAudioSession: true,
            onStart: () => {
              if (ours()) events.words(base + Math.min(1, words));
            },
            onBoundary: (event: { charIndex?: number } | undefined) => {
              if (ours() && typeof event?.charIndex === "number") events.words(base + wordsThrough(chunk, event.charIndex));
            },
            onDone: ended,
            onError: ended,
          });
        }
      };
      more = (piece) => {
        if (!ours() || !open) return;
        if (ready) say(piece);
        else waiting.push(piece);
      };
      close = () => {
        if (!ours()) return;
        open = false;
        settle();
      };
      const session = Platform.OS === "ios" ? setAudioModeAsync(SPEAKING_AUDIO) : undefined;
      void Promise.all([phoneVoice(), session?.catch(() => undefined)]).then(([found]) => {
        if (!ours()) return;
        voice = found;
        ready = true;
        waiting.splice(0).forEach(say);
        settle();
      });
    },
    more: (text) => more(text),
    close: () => close(),
    stop() {
      speaking += 1;
      void Speech.stop();
    },
  };
}
