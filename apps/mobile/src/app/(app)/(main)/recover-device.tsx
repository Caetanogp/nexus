import { CoreError, type DeviceReset } from "@nexus/kit";
import { b64u } from "@nexus/kit/e2e";
import { thisDevice } from "@nexus/kit/pairing";
import { useFocusEffect } from "expo-router";
import { useCallback, useRef, useState } from "react";
import { ScrollView, Text } from "react-native";
import { useCore } from "@/auth";
import { DEVICE_NAME } from "@/code-reader";
import { ConnectButton } from "@/connect-controls";
import { TextInput } from "@/controls";
import { createDeviceKey, loadDeviceKey } from "@/device-key";
import { Blank, Loading } from "@/list";
import { forgetDevices } from "@/remote-cache";
import { shownError } from "@/shown-error";
import { text, useTheme } from "@/theme";

type View =
  | { kind: "loading" }
  | { kind: "error"; message: string }
  | { kind: "ready"; reset: DeviceReset | null }
  | { kind: "claimed" };

export default function RecoverDevice() {
  const core = useCore();
  const theme = useTheme();
  const [view, setView] = useState<View>({ kind: "loading" });
  const [code, setCode] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();
  const running = useRef(false);

  useFocusEffect(useCallback(() => {
    const controller = new AbortController();
    void core.e2eDeviceReset(controller.signal).then(
      ({ reset }) => { if (!controller.signal.aborted) setView({ kind: "ready", reset }); },
      (failure: unknown) => {
        if (controller.signal.aborted) return;
        // An older Gateway has no device resets (404): none is pending.
        if (failure instanceof CoreError && failure.status === 404) setView({ kind: "ready", reset: null });
        else setView({ kind: "error", message: shownError(failure) });
      },
    );
    return () => controller.abort();
  }, [core]));

  async function claim(reset: DeviceReset) {
    if (running.current) return;
    running.current = true;
    setBusy(true);
    setError(undefined);
    try {
      const { devices } = await core.e2eDevices();
      const stored = await loadDeviceKey();
      const existing = stored ? thisDevice(devices, stored) : undefined;
      if (existing?.state !== "trusted") {
        const key = stored && !existing ? stored : await createDeviceKey();
        await core.claimE2eDeviceReset({
          resetId: reset.id,
          claimCode: code.trim(),
          name: DEVICE_NAME,
          encryptionKey: b64u(key.encryptionKey),
          signingKey: b64u(key.signingKey),
        });
      }
      forgetDevices(core);
      setCode("");
      setView({ kind: "claimed" });
    } catch (failure) {
      setError(shownError(failure));
    } finally {
      setBusy(false);
      running.current = false;
    }
  }

  if (view.kind === "loading") return <Loading alone rows={2} />;
  if (view.kind === "error") return <Blank title="Couldn't check device recovery" body={view.message} />;
  if (view.kind === "claimed") {
    return <Blank title="This device is trusted" body="You can approve other devices from this device." />;
  }
  const { reset } = view;
  if (!reset) {
    return <Blank title="No device reset is pending" body="Ask an organization owner or admin to start a device reset." />;
  }

  return (
    <ScrollView contentContainerStyle={{ padding: 20, gap: 16 }} keyboardShouldPersistTaps="handled">
      <Text style={[text.body, { color: theme.foreground }]}>
        You can use your one-time code after {new Date(reset.readyAt).toLocaleString()}.
      </Text>
      <Text style={[text.secondary, { color: theme.muted }]}>
        A reset makes this phone your first trusted device. Your old devices lose access to new encrypted sessions.
      </Text>
      <TextInput
        accessibilityLabel="One-time reset code"
        value={code}
        onChangeText={setCode}
        autoCapitalize="characters"
        autoCorrect={false}
        secureTextEntry
        style={[text.body, { color: theme.foreground, borderColor: theme.border, borderWidth: 1, padding: 12 }]}
      />
      <ConnectButton label="Recover device access" icon="keys" primary busy={busy} disabled={!code.trim()}
        onPress={() => void claim(reset)} />
      {error ? <Text accessibilityLiveRegion="polite" style={[text.secondary, { color: theme.danger }]}>{error}</Text> : null}
    </ScrollView>
  );
}
