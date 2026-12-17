/** This phone's Remote control consent (`remote-control-consent.ts`), kept as the device key is: this device only. */
import * as SecureStore from "expo-secure-store";
import { DEVELOPMENT_NAMESPACE } from "./development";
import { consentStore } from "./remote-control-consent";

const KEY = `nexus.remote-control-consent.v1${DEVELOPMENT_NAMESPACE}`;
const STORE = { keychainAccessible: SecureStore.AFTER_FIRST_UNLOCK_THIS_DEVICE_ONLY };

export const remoteControlConsent = consentStore({
  read: async () => {
    const value = await SecureStore.getItemAsync(KEY, STORE);
    return value === "on" || value === "declined" ? value : undefined;
  },
  write: (value) => SecureStore.setItemAsync(KEY, value, STORE),
  clear: () => SecureStore.deleteItemAsync(KEY, STORE),
});

/** Whether the person enabled Remote control on this phone: the phone uses Gateway's session server only then. */
export function remoteControlOn(): boolean {
  return remoteControlConsent.given() === true;
}
