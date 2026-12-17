/**
 * "Enable Remote control on this phone?" (`remote-control-consent.ts`). The prompt shows on its own once per
 * organization, after sign-in, unless the person said "Not now" there or the account is end to end. The Remote control
 * row in Settings shows it again (`useRemoteControlSetting`). With a sign-in older than 18 hours, it asks the person to
 * sign in again first; that renews the sign-in in place (`sign-in-again.ts`), then the prompt shows. Enable also
 * records the consent on Gateway (`use-session-server.ts`).
 */
import type { CoreClient } from "@nexus/kit";
import type { ServerConsent } from "@nexus/kit/session-server-protocol";
import { addNetworkStateListener } from "expo-network";
import { useCallback, useEffect, useMemo, useState, useSyncExternalStore } from "react";
import { Alert, AppState, Platform } from "react-native";
import type { Provider } from "./app-sign-in";
import { useAuth } from "./auth";
import { consentStep, launchPrompt, promptConsent, shouldAsk, turnOff } from "./remote-control-consent";
import { remoteControlConsent } from "./remote-control-consent-store";
import { consentHeaders, withdrawConsent } from "./server-consent";
import { phoneIdentity } from "./server-identity";

/** The sign-in screen's ways in (`app/sign-in.tsx`). */
const METHODS: Provider[] = Platform.OS === "ios" ? ["apple", "google", "email"] : ["google", "email"];

/** Gateway's record of this phone's consent; `undefined` when Gateway did not answer. */
async function serverConsent(core: CoreClient, gateway: string): Promise<ServerConsent | undefined> {
  const identity = await phoneIdentity(core);
  return core.readServerConsent(await consentHeaders(core, gateway, identity));
}

const useGiven = () => useSyncExternalStore(remoteControlConsent.subscribe, remoteControlConsent.given, () => undefined);

/** Shows the prompt, or the sign-in again prompt for an old sign-in. "Not now" is kept for this account. */
function useAsk() {
  const { signedInAt, provider, signInAgain } = useAuth();
  return useCallback(() => {
    const step = consentStep(false, signedInAt, Date.now());
    if (step === "on") return;
    promptConsent(step, signedInAt, {
      provider,
      methods: METHODS,
      show: (alert) => {
        const buttons = alert.buttons.map((button) =>
          button.style === "cancel" ? { ...button, onPress: () => void remoteControlConsent.decline().catch(() => undefined) } : button);
        Alert.alert(alert.title, alert.body, buttons);
      },
      grant: (at) => void remoteControlConsent.grant(at, Date.now()).catch(() => undefined),
      signInAgain: async (chosen) => !!(await signInAgain(chosen)),
      failed: (e) => Alert.alert("Couldn't sign in again", e instanceof Error ? e.message : String(e)),
      now: () => new Date().toISOString(),
    });
  }, [signedInAt, provider, signInAgain]);
}

/** A count that goes up when the app comes to the foreground or the network comes back. */
function useWakeups() {
  const [wakeups, setWakeups] = useState(0);
  useEffect(() => {
    const again = () => setWakeups((n) => n + 1);
    const app = AppState.addEventListener("change", (state) => { if (state === "active") again(); });
    const network = addNetworkStateListener((state) => { if (state.isConnected) again(); });
    return () => { app.remove(); network.remove(); };
  }, []);
  return wakeups;
}

/** Mounted once: the prompt on its own, after sign-in. */
export function useRemoteControlConsent() {
  const { core, gateway } = useAuth();
  const given = useGiven();
  const ask = useAsk();
  const wakeups = useWakeups();
  // Once per launch and signed-in client (a new organization is a new client), once Gateway answered.
  // eslint-disable-next-line react-hooks/exhaustive-deps
  const prompt = useMemo(() => launchPrompt(), [core]);
  useEffect(() => {
    if (core) void remoteControlConsent.load();
  }, [core]);
  useEffect(() => {
    if (!core || !gateway || given !== false || remoteControlConsent.declined()) return;
    void prompt.run(() => serverConsent(core, gateway), (server) => {
      if (shouldAsk(remoteControlConsent.given(), remoteControlConsent.declined(), server)) ask();
    });
  }, [core, gateway, given, ask, prompt, wakeups]);
}

/**
 * The Remote control row in Settings. `endToEnd`: the account keeps sessions end to end, so the row is not shown.
 * On shows the same prompt. Off keeps no consent here and withdraws it on Gateway; the person stays signed in.
 */
export function useRemoteControlSetting() {
  const { core, gateway } = useAuth();
  const given = useGiven();
  const ask = useAsk();
  const [endToEnd, setEndToEnd] = useState(false);
  useEffect(() => {
    if (!core || !gateway) return;
    let live = true;
    void remoteControlConsent.load();
    void serverConsent(core, gateway).then((server) => { if (live) setEndToEnd(server?.endToEnd === true); }, () => undefined);
    return () => { live = false; };
  }, [core, gateway]);
  const set = useCallback((on: boolean) => {
    if (on) return ask();
    if (!core || !gateway) return;
    turnOff(remoteControlConsent, () => withdrawConsent(core, gateway))
      .catch((e: unknown) => Alert.alert("Couldn't turn off Remote control on Gateway", e instanceof Error ? e.message : String(e)));
  }, [ask, core, gateway]);
  return { on: given === true, endToEnd, set };
}
