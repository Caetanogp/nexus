import { speechChunks } from "@/answer-text";
import type { SpeakEvents, Speaker } from "@/voice";
import { begun, spread, timed, wordCount } from "@/voice-reveal";
import { splitSentences } from "@/voice-sentences";
import type { Speech, SpeechAsk } from "@/voice-speech";

/**
 * Voice mode's answers in the Gateway's ElevenLabs voice, one sentence at a time (the desktop's
 * `voice/gateway_voice.rs`). Sentences come with `speak` and `more` while the answer streams. At most `AHEAD` are
 * fetched at once, in order, each with the sentence before and after it. The next sentence loads while one plays and
 * starts as it ends. A clock moves the sentences on and tells how many words have begun: from the Gateway's word
 * timings, or else spread over the audio's real duration by characters.
 *
 * When the Gateway refuses a sentence, the phone's own voice says the rest of the answer. A 503 (no voice key) or a
 * 402 (the voice minutes are used up) keeps the phone's voice for every later answer too.
 */

/** The longest sentence the Gateway says at once; a longer one is cut. */
export const GATEWAY_CHUNK = 300;
/** Sentences fetched at once, the one playing not counted. */
export const AHEAD = 2;
/** The next sentence starts when the one playing has this little left, in seconds: about one tick. */
export const LEAD = 0.05;
/** How often the clock moves the sentences on and reads the player's position. */
export const TICK_MS = 50;

/** One sentence's audio, loaded and ready to play. */
export interface Sound {
  play(): void;
  stop(): void;
  /** It played to its end, or failed. */
  readonly finished: boolean;
  /** Its length, once known, and how far it played, in seconds. */
  readonly duration: number;
  readonly position: number;
}

export interface GatewayVoiceOptions {
  /** Fetches one sentence's speech. A refusal rejects with the HTTP status (a `CoreError`). */
  say: (ask: SpeechAsk, signal: AbortSignal) => Promise<Speech>;
  /** Loads MP3 bytes to play; undefined when they cannot play. */
  load: (audio: Uint8Array) => Sound | undefined;
  /** The phone's voice, for what the Gateway does not say. */
  fallback: Speaker;
  /** Readies the audio first (iOS's playback session). */
  session?: () => Promise<unknown>;
  /** Runs `run` every `ms` until the result is called. */
  every?: (ms: number, run: () => void) => () => void;
}

/** A failure's HTTP status, from a `CoreError` or anything shaped like one. */
const statusOf = (error: unknown) => {
  const status = (error as { status?: unknown } | null)?.status;
  return typeof status === "number" ? status : undefined;
};

/** The pieces the Gateway says for `text`: its sentences, each cut to the limit. */
export const pieces = (text: string) => splitSentences(text).flatMap((sentence) => speechChunks(sentence, GATEWAY_CHUNK));

interface Fetching {
  text: string;
  result?: { speech: Speech } | { error: unknown };
}

interface Playing {
  sound: Sound;
  text: string;
  words: number;
  starts?: number[];
}

/** The seconds left to play; unknown (infinite) until the player knows the duration. */
const left = (playing: Playing) => (playing.sound.duration > 0 ? Math.max(0, playing.sound.duration - playing.sound.position) : Infinity);

/** The words of `playing` begun on the player's clock. */
function begunIn(playing: Playing): number {
  if (!playing.starts && playing.sound.duration > 0) playing.starts = spread(playing.text, playing.sound.duration);
  return Math.min(playing.words, begun(playing.starts ?? [], playing.sound.position));
}

const everyDefault = (ms: number, run: () => void) => {
  const timer = setInterval(run, ms);
  return () => clearInterval(timer);
};

export function gatewaySpeaker(options: GatewayVoiceOptions): Speaker {
  const { say, load, fallback } = options;
  const every = options.every ?? everyDefault;
  /** The Gateway refused for good (503, 402): the phone's voice says every answer. */
  let phoneOnly = false;
  let run: ReturnType<typeof answer> | undefined;

  /** One answer, from `speak` to its end or `stop`. */
  function answer(events: SpeakEvents) {
    const controller = new AbortController();
    let open = true;
    let over = false;
    let ready = false;
    /** The Gateway refused this answer: the phone's voice says the rest. */
    let fallen = phoneOnly;
    const queue: string[] = [];
    const fetching: Fetching[] = [];
    let asked: string | undefined;
    let current: Playing | undefined;
    let next: Playing | undefined;
    /** Sentences that started early and play their last moment out. */
    const ending: Sound[] = [];
    /** The words of the sentences already said. */
    let said = 0;
    let reported = -1;
    /** The phone's voice: what it waits to say, whether it started and ended, and its words begun. */
    const phoneQueue: string[] = [];
    let phone: "idle" | "speaking" | "done" = "idle";
    let cancelTick: (() => void) | undefined;

    const report = (words: number) => {
      if (words === reported) return;
      reported = words;
      events.words(words);
    };

    const fetchAhead = () => {
      while (fetching.length < AHEAD && queue.length) {
        const text = queue.shift()!;
        const entry: Fetching = { text };
        const ask: SpeechAsk = { text, previous: asked, next: queue[0] };
        asked = text;
        fetching.push(entry);
        say(ask, controller.signal).then(
          (speech) => (entry.result = { speech }),
          (error: unknown) => (entry.result = { error }),
        ).then(advance);
      }
    };

    const fallBack = (texts: string[], error: unknown) => {
      const status = statusOf(error);
      if (status === 503 || status === 402) phoneOnly = true;
      fallen = true;
      controller.abort();
      phoneQueue.push(...texts, ...fetching.splice(0).map((entry) => entry.text), ...queue.splice(0));
    };

    /** Loads the first fetched sentence once it came, unless one already waits. */
    const takeLoaded = () => {
      const first = fetching[0];
      if (next || !first?.result) return;
      fetching.shift();
      if ("error" in first.result) return fallBack([first.text], first.result.error);
      const sound = load(first.result.speech.audio);
      if (!sound) return fallBack([first.text], undefined);
      next = { sound, text: first.text, words: wordCount(first.text), starts: timed(first.text, first.result.speech.words) };
    };

    const startNext = () => {
      if (!next) return;
      if (current) {
        said += current.words;
        ending.push(current.sound);
      }
      current = next;
      next = undefined;
      current.sound.play();
    };

    const speakPhone = () => {
      if (phone !== "idle" || !phoneQueue.length) return;
      phone = "speaking";
      const base = said;
      const words = wordCount(phoneQueue.join(" "));
      fallback.speak(phoneQueue.splice(0).join(" "), {
        words: (count) => {
          if (!over) report(base + Math.min(count, words));
        },
        done: () => {
          if (over) return;
          said = base + words;
          phone = "done";
          advance();
        },
      });
      if (!open) fallback.close();
    };

    const finish = () => {
      over = true;
      cancelTick?.();
      events.done();
    };

    function advance() {
      if (over || !ready) return;
      if (current?.sound.finished) {
        said += current.words;
        current = undefined;
      }
      for (const sound of ending.splice(0)) if (!sound.finished) ending.push(sound);
      if (!fallen) {
        takeLoaded();
        fetchAhead();
      }
      if (next && (!current || left(current) <= LEAD)) startNext();
      if (current) return report(said + begunIn(current));
      if (next) return;
      if (fallen) {
        speakPhone();
        // The phone's voice ends only after `close`, so nothing waits once it is done.
        if (phone === "speaking") return;
      } else if (fetching.length || queue.length) return;
      report(said);
      if (!open) finish();
    }

    const add = (text: string) => {
      const parts = pieces(text);
      if (fallen) {
        if (phone === "speaking") fallback.more(parts.join(" "));
        else phoneQueue.push(...parts);
      } else queue.push(...parts);
      advance();
    };

    const begin = (text: string) => {
      const parts = pieces(text);
      if (!parts.length && !open) return finish();
      (fallen ? phoneQueue : queue).push(...parts);
      // The Gateway's fetches start at once; the audio waits for the session.
      if (!fallen) fetchAhead();
      void (options.session?.() ?? Promise.resolve())
        .catch(() => undefined)
        .then(() => {
          if (over) return;
          ready = true;
          cancelTick = every(TICK_MS, advance);
          advance();
        });
    };

    return {
      begin,
      more: (text: string) => {
        if (!over && open) add(text);
      },
      close: () => {
        if (over || !open) return;
        open = false;
        if (phone === "speaking") fallback.close();
        advance();
      },
      stop: () => {
        if (over) return;
        over = true;
        open = false;
        cancelTick?.();
        controller.abort();
        for (const sound of [current?.sound, next?.sound, ...ending]) sound?.stop();
        current = next = undefined;
        ending.length = queue.length = fetching.length = phoneQueue.length = 0;
        fallback.stop();
      },
    };
  }

  return {
    speak(text, events) {
      run?.stop();
      fallback.stop();
      run = answer(events);
      run.begin(text);
    },
    more: (text) => run?.more(text),
    close: () => run?.close(),
    stop() {
      run?.stop();
      run = undefined;
      fallback.stop();
    },
  };
}
