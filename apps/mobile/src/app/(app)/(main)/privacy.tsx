import { useFocusEffect } from "expo-router";
import { useCallback, useState } from "react";
import { Alert } from "react-native";
import { keptConsent } from "@/consent-sheet";
import { Switch } from "@/controls";
import { keptDictationConsent } from "@/dictation";
import { Page, Row, Section } from "@/list";
import { errorReportsOn, setErrorReports } from "@/reporting";
import { useHiddenAuthors } from "@/use-hidden-authors";
import { useRemoteControlSetting } from "@/use-remote-control-consent";
import { keptVoiceConsent, voiceAvailable } from "@/voice-mode";

/** A permission Privacy withdraws: `withdraw` is false when the change was not saved. */
type Kept = { load(): string[] | undefined; withdraw(): boolean };

/** Asks before it withdraws `kept`, and says when the change was not saved. */
const withdrawing = (kept: Kept, body: string, unsaved: string, done: () => void) => () =>
  Alert.alert("Withdraw permission?", body, [
    { text: "Cancel", style: "cancel" },
    {
      text: "Withdraw",
      style: "destructive",
      onPress: () => {
        const saved = kept.withdraw();
        done();
        if (!saved) Alert.alert("Couldn't save the change", unsaved);
      },
    },
  ]);

/**
 * Privacy, under You (the desktop's Privacy row): the permissions to send chats to AI providers and the voice to
 * speech providers, to withdraw (App Review 5.1.1(ii)), the people and content you hid (`hidden-content.tsx`, App
 * Review 1.2), Remote control on this phone, and the switch for error and crash reports. Moved here from
 * Settings' foot.
 */
export default function Privacy() {
  // What the person allowed, read again each time the page shows: the chat's questions set it.
  const [aiAllowed, setAiAllowed] = useState(false);
  const [dictationAllowed, setDictationAllowed] = useState(false);
  const [voiceAllowed, setVoiceAllowed] = useState(false);
  const { hidden } = useHiddenAuthors();
  const remoteControl = useRemoteControlSetting();
  const reload = useCallback(() => {
    setAiAllowed(!!keptConsent.load()?.length);
    setDictationAllowed(!!keptDictationConsent.load()?.length);
    setVoiceAllowed(!!keptVoiceConsent.load()?.length);
  }, []);
  useFocusEffect(reload);
  const withdrawAi = withdrawing(
    keptConsent,
    "Nexus sends nothing to an AI provider until you allow it again. It asks before your next message.",
    "Nexus asks before your next message. If you restart the app, withdraw again here.",
    reload,
  );
  const withdrawDictation = withdrawing(
    keptDictationConsent,
    "Nexus sends no voice to AssemblyAI until you allow it again. It asks the next time you dictate.",
    "Nexus asks the next time you dictate. If you restart the app, withdraw again here.",
    reload,
  );
  const withdrawVoice = withdrawing(
    keptVoiceConsent,
    "Voice mode doesn't listen until you allow it again. It asks the next time you start it.",
    "Nexus asks the next time you start voice mode. If you restart the app, withdraw again here.",
    reload,
  );

  // Error and crash reports, on until the person turns them off. Off deletes the reports the app kept.
  const [reports, setReports] = useState(errorReportsOn);
  const switchReports = (on: boolean) => {
    const saved = setErrorReports(on);
    setReports(errorReportsOn());
    if (!saved)
      Alert.alert(
        "Couldn't save the change",
        on ? "Reports stay off. Try again." : "Nexus sends no reports until the app restarts. After a restart, turn reports off again here.",
      );
  };

  return (
    <Page>
      <Section
        footer={aiAllowed ? "Tap to withdraw. Nexus then asks before your next message." : "Nexus asks before it sends a chat to an AI provider."}
      >
        <Row
          icon="brain"
          bareIcon
          label="AI providers"
          value={aiAllowed ? "Allowed" : "Asks first"}
          onPress={aiAllowed ? withdrawAi : undefined}
          accessibilityHint={aiAllowed ? "Withdraws your permission to send chats to AI providers" : undefined}
        />
      </Section>
      <Section footer="Nexus asks before your voice goes to a speech provider. Tap an allowed one to withdraw it.">
        <Row
          icon="mic"
          bareIcon
          label="Dictation"
          value={dictationAllowed ? "Allowed" : "Asks first"}
          onPress={dictationAllowed ? withdrawDictation : undefined}
          accessibilityHint={dictationAllowed ? "Withdraws your permission to send your voice to AssemblyAI" : undefined}
        />
        {voiceAvailable ? (
          <Row
            icon="mic"
            bareIcon
            label="Voice mode"
            value={voiceAllowed ? "Allowed" : "Asks first"}
            onPress={voiceAllowed ? withdrawVoice : undefined}
            accessibilityHint={voiceAllowed ? "Withdraws your permission for voice mode's speech providers" : undefined}
          />
        ) : null}
      </Section>
      {remoteControl.endToEnd ? null : (
        <Section footer="Show and control your computers' sessions from this phone. Off stays signed in.">
          <Row
            icon="computer"
            bareIcon
            label="Remote control"
            accessory={<Switch value={remoteControl.on} onValueChange={remoteControl.set} accessibilityLabel="Remote control" />}
          />
        </Section>
      )}
      <Section footer="People and content you hid on this phone. Unhide them there.">
        <Row
          icon="shield"
          bareIcon
          label="Hidden people and content"
          value={hidden.length ? String(hidden.length) : "None"}
          href="/hidden-content"
        />
      </Section>
      <Section footer="What failed and where in the app's code, never your chats. Off deletes the reports not sent yet.">
        <Row
          icon="pulse"
          bareIcon
          label="Send crash and error reports"
          accessory={<Switch value={reports} onValueChange={switchReports} accessibilityLabel="Send crash and error reports" />}
        />
      </Section>
    </Page>
  );
}
