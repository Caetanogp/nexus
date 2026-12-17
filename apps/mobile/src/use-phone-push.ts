import type { PhonePushChange, PhonePushSettings } from "@nexus/kit";
import * as Notifications from "expo-notifications";
import { useFocusEffect } from "expo-router";
import { useCallback, useEffect, useState } from "react";
import { AppState, Platform } from "react-native";
import { useArtifacts, useStored } from "@/auth";
import { pushesHere } from "@/push";
import { askForPush } from "@/use-push";

/**
 * Push to this phone, for Notification settings: Gateway's two switches, and whether the system lets the app show a
 * push. `settings` stays `null` while Gateway cannot push to this platform, so the screen shows nothing. Turning a
 * switch on asks the system once, as a session does (`usePushAsk`). `blocked`: the person said no, and only the
 * system's Settings can change it.
 */
export function usePhonePush() {
  const artifacts = useArtifacts();
  const asked = useStored<boolean>("choice", "push-asked");
  const [settings, setSettings] = useState<PhonePushSettings | null>(null);
  const [blocked, setBlocked] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const readPermission = useCallback(() => {
    void Notifications.getPermissionsAsync().then((p) => setBlocked(!p.granted && !p.canAskAgain), () => undefined);
  }, []);
  useFocusEffect(
    useCallback(() => {
      readPermission();
      artifacts.phonePushSettings().then((next) => setSettings(pushesHere(next, Platform.OS) ? next : null), (e: Error) => setError(e.message));
    }, [artifacts, readPermission]),
  );
  // Back from the system's Settings: the person may have allowed notifications there.
  useEffect(() => {
    const foreground = AppState.addEventListener("change", (state) => { if (state === "active") readPermission(); });
    return () => foreground.remove();
  }, [readPermission]);

  const set = (change: PhonePushChange) => {
    if (!settings || saving) return;
    const before = settings;
    setSettings({ ...settings, ...change });
    setSaving(true);
    setError(null);
    if (Object.values(change).some(Boolean)) {
      asked.save(true);
      void askForPush(artifacts).then(() => readPermission());
    }
    artifacts
      .setPhonePushSettings(change)
      .then((next) => setSettings(pushesHere(next, Platform.OS) ? next : null), (e: Error) => {
        setSettings(before);
        setError(e.message);
      })
      .finally(() => setSaving(false));
  };

  return { settings, blocked, saving, error, set };
}
