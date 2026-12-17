/** This phone's Remote control consent (`remote-control-consent.ts`), kept as the device key is: this device only. */
import * as SecureStore from "expo-secure-store";
import { DEVELOPMENT_NAMESPACE } from "./development";
import { consentStore } from "./remote-control-consent";

/** One item holds each account's answer (`consentAccount`), so another organization asks again. */
const KEY = `nexus.remote-control-consent.v2${DEVELOPMENT_NAMESPACE}`;
/** The first build kept one answer for every organization. It is not carried over: each organization asks once. */
const OLD_KEY = `nexus.remote-control-consent.v1${DEVELOPMENT_NAMESPACE}`;
const STORE = { keychainAccessible: SecureStore.AFTER_FIRST_UNLOCK_THIS_DEVICE_ONLY };

async function answers(): Promise<Record<string, unknown>> {
  const raw = await SecureStore.getItemAsync(KEY, STORE);
  const value: unknown = raw ? JSON.parse(raw) : {};
  return value && typeof value === "object" && !Array.isArray(value) ? (value as Record<string, unknown>) : {};
}

export const remoteControlConsent = consentStore({
  read: async (account) => {
    void SecureStore.deleteItemAsync(OLD_KEY, STORE).catch(() => undefined);
    const value = (await answers())[account];
    return value === "on" || value === "declined" ? value : undefined;
  },
  write: async (account, value) => SecureStore.setItemAsync(KEY, JSON.stringify({ ...(await answers()), [account]: value }), STORE),
  clear: async () => {
    await SecureStore.deleteItemAsync(OLD_KEY, STORE).catch(() => undefined);
    await SecureStore.deleteItemAsync(KEY, STORE);
  },
});

/** Whether the person enabled Remote control on this phone: the phone uses Gateway's session server only then. */
export function remoteControlOn(): boolean {
  return remoteControlConsent.given() === true;
}
