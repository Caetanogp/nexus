import { requireOptionalNativeModule } from "expo";
import { setAudioModeAsync } from "expo-audio";
import type { ExpoSpeechRecognitionModuleType } from "expo-speech-recognition/build/ExpoSpeechRecognitionModule.types";
import { useCallback, useEffect, useRef, useState, type ComponentRef } from "react";
import { AccessibilityInfo, Alert, AppState, Linking, Platform, Pressable, ScrollView, StyleSheet, Text, View } from "react-native";
import { useSharedValue, type SharedValue } from "react-native-reanimated";
import { useCore } from "@/auth";
import { Icon, type IconName } from "@/icon";
import { haptic } from "@/haptics";
import { useScreenFocused } from "@/screen-focus";
import { agreeToVoice, keptAt, VOICE_CONSENT, voiceConsentText } from "@/dictation-consent";
import { load, removeNow, save } from "@/store";
import { font, text, type Theme } from "@/theme";
import { createVoiceMode, DENIED, hearing, SPEAKING_AUDIO, voiceOn, VOICE_WORD, type Recognizer, type VoiceMode, type VoiceReply, type VoiceState } from "@/voice";
import { VoiceMark } from "@/voice-mark";
import { useAssistantName } from "@/use-assistant-name";
import { gatewaySpeaker } from "@/voice-gateway";
import { LANGUAGE, phoneSpeaker } from "@/voice-phone";
import { loadSound } from "@/voice-player";
import { captionParts } from "@/voice-reveal";
import { speechFetcher } from "@/voice-speech";
import type { AgentConnect } from "@nexus/kit";
import { connectCard } from "@/assistant-cards";
import { ConnectCard } from "@/connect-card";
import { open as openLink } from "@/markdown";

/**
 * Voice mode in the Assistant (A18, A25): expo-speech-recognition turns the voice into words, on the phone when it can
 * (`requiresOnDeviceRecognition`). The Gateway's ElevenLabs voice says the answer sentence by sentence
 * (`POST /v1/chat/voice-speech`, `voice-gateway.ts`), and expo-speech does when the Gateway has none. `voice.ts` runs
 * the turns.
 * A build before this module, or Expo Go, has no recognizer, so it shows no voice button.
 */
const recognizer = requireOptionalNativeModule<ExpoSpeechRecognitionModuleType>("ExpoSpeechRecognition");

/** Whether the Assistant offers voice mode: the build's flag, and the recognizer in the build. */
export const voiceAvailable = voiceOn(process.env.EXPO_PUBLIC_NEXUS_AGENT_VOICE) && recognizer !== null;

/** The recognizer for one turn after another. Results carry the best transcript only. */
function phoneRecognizer(native: ExpoSpeechRecognitionModuleType): Recognizer {
  return {
    permit: () => native.requestPermissionsAsync().then((answer) => answer.granted, () => false),
    start: ({ onDevice }) =>
      native.start({
        lang: LANGUAGE,
        interimResults: true,
        continuous: false,
        maxAlternatives: 1,
        addsPunctuation: true,
        requiresOnDeviceRecognition: onDevice,
        volumeChangeEventOptions: { enabled: true, intervalMillis: 60 },
      }),
    stop: () => native.stop(),
    abort: () => native.abort(),
  };
}

/** The person's Allow for voice mode's recognizer and voice, kept on the device. Privacy withdraws it. */
export const keptVoiceConsent = keptAt(VOICE_CONSENT, { load, save, removeNow });

/**
 * The first press says where the voice and the answers go (A11, App Review 5.1.2(i)), and listens only after Allow. It
 * asks again when the voice would go somewhere new.
 */
function allowHearing(onDevice: boolean): Promise<boolean> {
  const where = hearing(onDevice, Platform.OS);
  const { title, message } = voiceConsentText(where);
  return agreeToVoice(where, keptVoiceConsent, () =>
    new Promise((answer) =>
      Alert.alert(
        title,
        message,
        [
          { text: "Not now", style: "cancel", onPress: () => answer(false) },
          { text: "Allow", onPress: () => answer(true) },
        ],
        { cancelable: true, onDismiss: () => answer(false) },
      ),
    ),
  );
}

export interface VoiceView {
  open: boolean;
  state: VoiceState;
  heard: string;
  said: string;
  problem: string | undefined;
  muted: boolean;
  /** The accounts Nexus asked to connect (A6·e): their Connect card shows under the captions until the person answers. */
  connects: AgentConnect[];
  toggleMute: () => void;
  level: SharedValue<number>;
  /** Opens voice mode and listens at once. */
  start: () => void;
  press: () => void;
  release: () => void;
  close: () => void;
}

/**
 * Voice mode for one screen. `ask` sends the words as a normal ask and hands on each piece of the answer as it
 * streams; `tone` is the agent profile's.
 */
export function useVoiceMode(ask: (words: string, text: (delta: string) => void) => Promise<VoiceReply>, tone?: string | null): VoiceView {
  const assistant = useAssistantName();
  const signedIn = useCore();
  const latestCore = useRef(signedIn);
  useEffect(() => {
    latestCore.current = signedIn;
  });
  const [open, setOpen] = useState(false);
  const [muted, setMuted] = useState(false);
  const [state, setState] = useState<VoiceState>("ready");
  const [heard, setHeard] = useState("");
  const [said, setSaid] = useState("");
  const [problem, setProblem] = useState<string>();
  const [connects, setConnects] = useState<AgentConnect[]>([]);
  const level = useSharedValue(0);
  const engine = useRef<VoiceMode>(undefined);
  const pressedAt = useRef(0);
  const latest = useRef(ask);
  useEffect(() => {
    latest.current = ask;
  });
  const focused = useScreenFocused();

  const close = useCallback(() => {
    engine.current?.end();
    engine.current = undefined;
    setOpen(false);
  }, []);

  const press = useCallback(() => {
    pressedAt.current = Date.now();
    void engine.current?.press();
  }, []);

  const start = useCallback(() => {
    if (!recognizer) return;
    engine.current?.end();
    setHeard("");
    setSaid("");
    setMuted(false);
    setProblem(undefined);
    setConnects([]);
    setState("ready");
    const onDevice = recognizer.supportsOnDeviceRecognition();
    engine.current = createVoiceMode(
      {
        recognizer: phoneRecognizer(recognizer),
        speaker: gatewaySpeaker({
          say: speechFetcher((request, signal) => latestCore.current.sayVoiceSpeech(request, signal)),
          load: loadSound,
          fallback: phoneSpeaker(tone),
          session: () => (Platform.OS === "ios" ? setAudioModeAsync(SPEAKING_AUDIO) : Promise.resolve()),
        }),
        onDevice,
        allow: () => allowHearing(onDevice),
        ask: (words, text) => latest.current(words, text),
        // A spoken yes opens the connector's card on Nexus UI's Integrations page, as the Connect card's button does.
        connect: (hint) => openLink(hint.url),
        later: (ms, run) => {
          const timer = setTimeout(run, ms);
          return () => clearTimeout(timer);
        },
      },
      {
        state: setState,
        heard: setHeard,
        said: setSaid,
        problem: setProblem,
        connect: setConnects,
        level: (value) => {
          level.value = value;
        },
      },
    );
    setOpen(true);
    press();
  }, [level, press, tone]);

  // The recognizer's events go to the engine, if voice mode is open. Subscribed from the start, so none comes too soon.
  useEffect(() => {
    if (!voiceAvailable || !recognizer) return;
    const subscriptions = [
      recognizer.addListener("result", (event) => engine.current?.heard.result(event.results[0]?.transcript ?? "")),
      recognizer.addListener("volumechange", (event) => engine.current?.heard.volume(event.value)),
      recognizer.addListener("error", (event) => engine.current?.heard.error(event.error)),
      recognizer.addListener("end", () => engine.current?.heard.end()),
    ];
    return () => subscriptions.forEach((subscription) => subscription.remove());
  }, []);
  // Leaving the screen or going to the background ends it. Not "inactive": iOS's permission prompt makes the app that.
  useEffect(() => {
    if (!focused) close();
  }, [focused, close]);
  useEffect(() => {
    const background = AppState.addEventListener("change", (next) => next === "background" && close());
    return () => {
      background.remove();
      engine.current?.end();
    };
  }, [close]);
  // The word is announced on a change, never while it listens: the microphone would hear it.
  useEffect(() => {
    if (open && state !== "listening") AccessibilityInfo.announceForAccessibility(`${assistant}: ${VOICE_WORD[state]}`);
  }, [open, state]);

  const release = useCallback(() => engine.current?.release(Date.now() - pressedAt.current), []);
  const toggleMute = () => {
    const next = !muted;
    haptic("selection");
    engine.current?.mute(next);
    setMuted(next);
  };
  return { open, state, heard, said, problem, muted, connects, toggleMute, level, start, press, release, close };
}

/** What the line under the word says about the mark, which is the Talk button. */
function talkHint(state: VoiceState, muted: boolean): string | undefined {
  if (muted) return undefined;
  if (state === "listening") return "Tap the mark to send";
  if (state === "speaking") return "Tap the mark to talk over";
  if (state === "ready" || state === "needs-you" || state === "cant-hear") return "Tap the mark to talk, or hold it";
  return undefined;
}

/** One of Mute · Type · End: a round disc with its icon, its name under it. End is the only filled one (A18). */
function FootButton({ icon, name, label, on, filled, theme, onPress }: { icon: IconName; name: string; label: string; on?: boolean; filled?: boolean; theme: Theme; onPress: () => void }) {
  return (
    <Pressable style={styles.footButton} onPress={onPress} accessibilityRole="button" accessibilityLabel={label} accessibilityState={on === undefined ? undefined : { selected: on }}>
      {({ pressed }) => (
        <>
          <View
            style={[
              styles.disc,
              filled ? { backgroundColor: theme.primary, borderColor: theme.primary } : { borderColor: theme.border },
              !filled && (on || pressed) && { backgroundColor: theme.fill },
              filled && pressed && styles.pressed,
            ]}
          >
            <Icon name={icon} size={18} color={filled ? theme.onPrimary : theme.foreground} />
          </View>
          <Text style={[styles.name, { color: theme.muted }]}>{name}</Text>
        </>
      )}
    </Pressable>
  );
}

/**
 * A18 on the phone: the mark at 96 px, which is the Talk button (tap to talk and tap again to send, or hold), its word,
 * the two captions, and Mute · Type · End at the foot, as the desktop and Nexus UI draw them. The captions have their
 * own room between the mark and the foot and scroll there, so a long answer never covers the buttons.
 */
export function VoiceModeView({ view, theme, bottom, onType }: { view: VoiceView; theme: Theme; bottom: number; onType: () => void }) {
  const spoken = useRef<ComponentRef<typeof ScrollView>>(null);
  const yours = useRef<ComponentRef<typeof ScrollView>>(null);
  const { state } = view;
  const assistant = useAssistantName();
  const talkLabel = state === "listening" ? "Stop listening" : state === "speaking" ? `Talk over ${assistant}` : "Talk";
  const waiting = view.muted || state === "thinking" || state === "interrupted";
  const hint = talkHint(state, view.muted);
  // While Nexus speaks, the word it says now is emphasized.
  const caption = state === "speaking" ? captionParts(view.said) : { before: view.said, current: "" };
  return (
    <View style={[styles.screen, { paddingBottom: Math.max(bottom, 12) }]}>
      <View style={styles.center}>
        <Pressable
          onPressIn={view.press}
          onPressOut={view.release}
          disabled={waiting}
          style={({ pressed }) => [styles.talk, waiting && styles.idle, pressed && styles.pressed]}
          accessibilityRole="button"
          accessibilityLabel={talkLabel}
          accessibilityHint="Tap to talk and tap again to send, or hold while you talk"
          accessibilityState={{ disabled: waiting, selected: state === "listening" }}
        >
          <VoiceMark state={state} level={view.level} size={96} theme={theme} />
        </Pressable>
        <Text style={[styles.word, { color: theme.foreground }]} accessibilityLiveRegion="polite">
          {view.muted && state === "ready" ? "Muted" : VOICE_WORD[state]}
        </Text>
        <Text style={[styles.hint, { color: theme.muted }]} importantForAccessibility="no" accessibilityElementsHidden>
          {view.muted ? "Unmute to talk" : (hint ?? " ")}
        </Text>
      </View>
      <View style={styles.captions}>
        {view.heard ? (
          // The person's live words: three lines show, scrolled to the newest words.
          <ScrollView ref={yours} style={styles.heard} showsVerticalScrollIndicator={false} onContentSizeChange={() => yours.current?.scrollToEnd({ animated: false })}>
            <Text style={[styles.you, { color: theme.muted }]}>{view.heard}</Text>
          </ScrollView>
        ) : null}
        {view.said ? (
          // Nexus's words appear as it says them: six lines show, scrolled to the word it says now.
          <ScrollView ref={spoken} style={styles.spoken} showsVerticalScrollIndicator={false} onContentSizeChange={() => spoken.current?.scrollToEnd({ animated: true })}>
            <Text style={[styles.nexus, { color: theme.foreground }]}>
              {caption.before}
              {caption.current ? <Text style={styles.current}>{caption.current}</Text> : null}
            </Text>
          </ScrollView>
        ) : null}
        {view.connects.map((hint) => (
          <ConnectCard key={hint.connector} view={connectCard(hint, assistant)} theme={theme} />
        ))}
        {view.problem ? (
          <Text style={[styles.you, { color: theme.muted }]} accessibilityRole="alert">
            {view.problem}
            {view.problem === DENIED ? (
              <Text style={[styles.link, { color: theme.foreground }]} onPress={() => void Linking.openSettings()} accessibilityRole="link">
                {" Open Settings"}
              </Text>
            ) : null}
          </Text>
        ) : null}
      </View>
      <View style={styles.foot}>
        <FootButton icon={view.muted ? "micOff" : "mic"} name={view.muted ? "Unmute" : "Mute"} label={view.muted ? "Unmute" : "Mute"} on={view.muted} theme={theme} onPress={view.toggleMute} />
        <FootButton
          icon="keyboard"
          name="Type"
          label="Type"
          theme={theme}
          onPress={() => {
            haptic("tap");
            onType();
          }}
        />
        <FootButton
          icon="close"
          name="End"
          label="End voice mode"
          filled
          theme={theme}
          onPress={() => {
            haptic("tap");
            view.close();
          }}
        />
      </View>
    </View>
  );
}

/** The foot's discs and the space between them (the desktop's `pane.rs`: 52 px, 36 px apart, names 8 px under). */
const DISC = 52;
const FOOT_GAP = 36;

const styles = StyleSheet.create({
  screen: { flex: 1, paddingHorizontal: 24 },
  center: { flex: 1, minHeight: 160, alignItems: "center", justifyContent: "center", gap: 4 },
  talk: { borderRadius: 48 },
  word: { ...text.base, fontFamily: font.medium },
  hint: { ...text.secondary, fontFamily: font.regular },
  captions: { gap: 10, minHeight: 120, flexShrink: 1, overflow: "hidden", paddingBottom: 28 },
  you: { ...text.secondary, fontFamily: font.regular },
  nexus: { ...text.lg, fontFamily: font.regular },
  current: { fontFamily: font.medium },
  spoken: { flexGrow: 0, maxHeight: text.lg.lineHeight * 6 },
  heard: { flexGrow: 0, maxHeight: text.secondary.lineHeight * 3 },
  link: { fontFamily: font.medium, textDecorationLine: "underline" },
  foot: { flexDirection: "row", alignItems: "flex-start", justifyContent: "center", gap: FOOT_GAP },
  footButton: { alignItems: "center", gap: 8, minWidth: 44 },
  disc: { width: DISC, height: DISC, borderRadius: DISC / 2, borderWidth: StyleSheet.hairlineWidth, alignItems: "center", justifyContent: "center" },
  name: { fontFamily: font.regular, fontSize: 13, lineHeight: 16 },
  idle: { opacity: 0.4 },
  pressed: { opacity: 0.7 },
});
