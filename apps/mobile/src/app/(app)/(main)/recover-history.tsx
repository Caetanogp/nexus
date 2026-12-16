import { useEffect, useRef, useState } from "react";
import { ScrollView, Text, View } from "react-native";
import { useCore } from "@/auth";
import { forgetTitle, useReader } from "@/code-reader";
import { ConnectButton } from "@/connect-controls";
import { TextInput } from "@/controls";
import { haptic } from "@/haptics";
import { Blank, Loading } from "@/list";
import { hasRecoveryCode, recoveredText, recoverHistory } from "@/recovery-unlock";
import { text, useTheme } from "@/theme";

/** Recover history, from the locked sessions list: the recovery code, typed once, unlocks every session it can. */
export default function RecoverHistory() {
  const core = useCore();
  const theme = useTheme();
  const reader = useReader(core);
  const ready = reader.state.kind === "ready" ? reader.state : undefined;
  const [personId, setPersonId] = useState<string>();
  const [code, setCode] = useState("");
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<string>();
  const running = useRef(false);
  useEffect(() => {
    let live = true;
    core.me().then(({ user }) => { if (live) setPersonId(user?.id); }, () => undefined);
    return () => { live = false; };
  }, [core]);

  if (!ready || !personId) return <Loading alone rows={2} />;
  if (!hasRecoveryCode(ready.devices)) return <Blank title="No recovery code" body="Set one up in Settings › Devices on your computer." />;

  const recover = async () => {
    if (running.current) return;
    running.current = true;
    setBusy(true);
    setResult(undefined);
    try {
      const done = await recoverHistory(core, ready, personId, code);
      for (const id of done.opened) forgetTitle(core, id);
      setCode("");
      setResult(recoveredText(done));
      haptic(done.unlocked ? "success" : "error");
    } catch (failure) {
      setResult(failure instanceof Error ? failure.message : String(failure));
      haptic("error");
    } finally {
      running.current = false;
      setBusy(false);
    }
  };

  return (
    <ScrollView contentContainerStyle={{ padding: 20, gap: 16 }} keyboardShouldPersistTaps="handled">
      <View style={{ gap: 8 }}>
        <Text style={[text.body, { color: theme.foreground }]}>Type the recovery code you saved when you set it up.</Text>
        <Text style={[text.secondary, { color: theme.muted }]}>This phone keeps its own key for each session it unlocks. The code itself is not kept.</Text>
      </View>
      <TextInput accessibilityLabel="Recovery code" value={code} onChangeText={setCode} autoCapitalize="characters" autoCorrect={false} secureTextEntry
        style={[text.body, { color: theme.foreground, borderColor: theme.border, borderWidth: 1, padding: 12 }]} />
      <ConnectButton label="Recover history" icon="keys" primary busy={busy} disabled={!code.trim()} onPress={() => void recover()} />
      {result ? <Text accessibilityLiveRegion="polite" style={[text.secondary, { color: theme.foreground }]}>{result}</Text> : null}
    </ScrollView>
  );
}
