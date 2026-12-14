import { createAudioPlayer } from "expo-audio";
import { File, Paths } from "expo-file-system";
import type { Sound } from "@/voice-gateway";

let count = 0;

/**
 * One sentence's MP3 as a `Sound` (`voice-gateway.ts`): written to the cache and loaded with expo-audio, so it starts
 * without a decoder's delay when the sentence before it ends. The file goes once it played or stopped.
 */
export function loadSound(audio: Uint8Array): Sound | undefined {
  const file = new File(Paths.cache, `voice-${Date.now()}-${(count += 1)}.mp3`);
  let finished = false;
  const forget = () => {
    finished = true;
    try {
      file.delete();
    } catch {
      // Already gone: the cache is the system's to clear.
    }
  };
  try {
    file.writeSync(audio);
    const player = createAudioPlayer({ uri: file.uri });
    player.addListener("playbackStatusUpdate", (status) => {
      if (!status.didJustFinish || finished) return;
      player.remove();
      forget();
    });
    return {
      play: () => player.play(),
      stop() {
        if (finished) return;
        player.pause();
        player.remove();
        forget();
      },
      get finished() {
        return finished;
      },
      get duration() {
        return finished ? 0 : player.duration || 0;
      },
      get position() {
        return finished ? 0 : player.currentTime || 0;
      },
    };
  } catch {
    forget();
    return undefined;
  }
}
