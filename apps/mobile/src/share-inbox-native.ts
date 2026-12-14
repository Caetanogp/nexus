import { requireOptionalNativeModule } from "expo";
import * as Crypto from "expo-crypto";

/**
 * The app's own module (`modules/share-inbox`), iOS only. Expo Go and Android lack it, and then the inbox is empty.
 * Every call fails quietly: an inbox that can't be read must not stop the app.
 */
const native = requireOptionalNativeModule<{
  list(): Promise<{ id: string; json: string; folder: string }[]>;
  copyImages(id: string, files: string[]): Promise<string[]>;
  remove(id: string): Promise<void>;
  clear(): Promise<void>;
  setAccount(key: string | null): Promise<void>;
  takeRequest(): Promise<string | null>;
  addListener(event: "onIntake", listener: () => void): { remove(): void };
}>("NexusShareInbox");

export const shareInboxAvailable = native !== null;

export const shareInbox = {
  list: () => native?.list().catch(() => []) ?? Promise.resolve([]),
  /** The import's photos, copied into the app's caches; throws when one can't be copied. */
  copyImages: (id: string, files: string[]) => (native && files.length ? native.copyImages(id, files) : Promise.resolve([])),
  remove: (id: string) => native?.remove(id).catch(() => undefined) ?? Promise.resolve(),
  clear: () => native?.clear().catch(() => undefined) ?? Promise.resolve(),
  setAccount: (key: string | null) => native?.setAccount(key).catch(() => undefined) ?? Promise.resolve(),
  /** The action Siri, Shortcuts or a control left for the app, removed as it is read; null when there is none. */
  takeRequest: () => native?.takeRequest().catch(() => null) ?? Promise.resolve(null),
  /** Calls `listener` when one of those actions leaves something while the app runs. Returns the unsubscribe. */
  watchIntake: (listener: () => void): (() => void) => {
    const subscription = native?.addListener("onIntake", listener);
    return () => subscription?.remove();
  },
};

/**
 * The key Save records with an import: the person's Gateway and user, hashed, so the inbox holds no account id. An
 * organization switch keeps it; another person's sign-in changes it.
 */
export function accountKey(gateway: string, user: string): Promise<string> {
  return Crypto.digestStringAsync(Crypto.CryptoDigestAlgorithm.SHA256, `${gateway}\n${user}`);
}
