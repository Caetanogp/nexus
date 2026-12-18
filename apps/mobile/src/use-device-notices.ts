import type { CoreClient, DeviceNotice, DeviceReset } from "@nexus/kit";
import { revokeWith, thisDevice, webCryptoSigner } from "@nexus/kit/pairing";
import { router } from "expo-router";
import { useEffect } from "react";
import { Alert, AppState } from "react-native";
import { useAuth } from "./auth";
import { loadDeviceKey } from "./device-key";
import { ACT_ELSEWHERE, answersNotice, CANCEL_ELSEWHERE, cancelResetBody, dismissBody, noticeText, phoneSigner, resetText, shownNotices, shownReset, type PhoneSigner } from "./device-notices";
import { forgetDevices, readDevices } from "./remote-cache";
import { shownError } from "./shown-error";

/** A push about a device (`devices.new`, `devices.reset`) asks for a check now. */
const asks = new Set<() => void>();
export function checkDeviceNotices(): void {
  for (const ask of asks) ask();
}

/** What showed this run of the app, so a return to the front does not ask twice; a push shows it again. */
const shown = new Set<string>();

/**
 * The person's new devices and an admin's reset of their devices, read when the app opens, comes to the front, or a
 * push about a device lands. Each shows once as a system alert. This phone answers with its own trusted device's key;
 * a phone with no such key says to act from a trusted computer.
 */
export function useDeviceNotices(): void {
  const { core } = useAuth();
  useEffect(() => {
    if (!core) return;
    let current = true;
    let running = false;
    // A push tap that comes while a read runs, or before the app is in front, waits for the next check.
    let asked = false;
    const check = (again = false) => {
      asked ||= again;
      if (running || AppState.currentState !== "active") return;
      running = true;
      const shows = asked;
      asked = false;
      void read(core, shows, () => current).catch(() => undefined).finally(() => {
        running = false;
        if (asked && current) check();
      });
    };
    const ask = () => check(true);
    asks.add(ask);
    check();
    const foreground = AppState.addEventListener("change", (state) => { if (state === "active") check(); });
    return () => { current = false; asks.delete(ask); foreground.remove(); };
  }, [core]);
}

async function read(core: CoreClient, again: boolean, current: () => boolean): Promise<void> {
  // An older Gateway has neither route: nothing to show.
  const [notices, reset] = await Promise.all([
    core.e2eNotices().then((answer) => answer.notices, () => []),
    core.e2eDeviceReset().then((answer) => shownReset(answer.reset), () => undefined),
  ]);
  if (!notices.length && !reset) return;
  const [holder, list] = await Promise.all([loadDeviceKey(), readDevices(core)]);
  const self = holder ? thisDevice(list.devices, holder) : undefined;
  const signer = phoneSigner(self, holder);
  if (!current()) return;
  const fresh = (key: string) => {
    if (!again && shown.has(key)) return false;
    shown.add(key);
    return true;
  };
  if (reset && fresh(`reset:${reset.id}`)) return showReset(core, reset, signer);
  const notice = shownNotices(notices, self?.id).find((entry) => fresh(`notice:${entry.deviceId}`));
  if (notice) showNotice(core, notice, signer);
}

function showNotice(core: CoreClient, notice: DeviceNotice, signer: PhoneSigner | undefined) {
  const text = noticeText(notice);
  if (!answersNotice(signer, notice)) return Alert.alert("New device", `${text}\n\n${ACT_ELSEWHERE}`);
  Alert.alert("New device", text, [
    { text: "Later", style: "cancel" },
    {
      text: "Not me, remove it",
      style: "destructive",
      onPress: () => void act("Couldn't remove it", async () => {
        try { await revokeWith(core, signer.device.id, webCryptoSigner(signer.holder), notice.deviceId); } finally { forgetDevices(core); }
      }),
    },
    { text: "It was me", onPress: () => void act("Couldn't keep it", async () => core.dismissE2eNotice(notice.deviceId, await dismissBody(signer, notice.deviceId))) },
  ]);
}

function showReset(core: CoreClient, reset: DeviceReset, signer: PhoneSigner | undefined) {
  const text = resetText(reset);
  if (!signer) {
    return Alert.alert("Device reset", `${text}\n\n${CANCEL_ELSEWHERE}`, [
      { text: "Later", style: "cancel" },
      { text: "Recover device access", onPress: () => router.push("/recover-device") },
    ]);
  }
  Alert.alert("Device reset", text, [
    { text: "Later", style: "cancel" },
    { text: "Cancel reset", style: "destructive", onPress: () => void act("Couldn't cancel the reset", async () => core.cancelE2eDeviceReset(await cancelResetBody(signer, reset.id))) },
  ]);
}

async function act(title: string, run: () => Promise<unknown>) {
  try {
    await run();
  } catch (e) {
    Alert.alert(title, shownError(e));
  }
}
