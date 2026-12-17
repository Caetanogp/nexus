/**
 * The person's one "Enable Remote control on this phone?" consent. It is the gate for Gateway's session server: before
 * it, the phone reads and steers sessions through the sealed path and the device links; after it, through the session
 * server. It is kept on this phone only, and only the person's own tap sets it. Nothing Gateway answers sets or clears
 * it: signing out on this phone clears it, with the device key.
 *
 * The consent needs a recent sign-in: within {@link FRESH_SIGN_IN_MS}. Past that, the phone asks the person to sign in
 * again first. Consent already given stays given.
 */
export const FRESH_SIGN_IN_MS = 18 * 60 * 60 * 1000;

/** `on`: consent given. `ask`: ask now. `sign_in_again`: the sign-in is too old to consent with. */
export type ConsentStep = "on" | "ask" | "sign_in_again";

/** What the phone does about consent, from the stored consent and when the person last signed in (RFC 3339). */
export function consentStep(consented: boolean, signedInAt: string | undefined, now: number): ConsentStep {
  if (consented) return "on";
  const at = signedInAt ? Date.parse(signedInAt) : NaN;
  // A sign-in from before the phone kept its time, or one from the future, counts as old.
  return Number.isFinite(at) && at <= now && now - at < FRESH_SIGN_IN_MS ? "ask" : "sign_in_again";
}

/** Where the consent is kept: the Keychain or the Android Keystore in the app (`remote-control-consent-store.ts`). */
export interface ConsentStorage {
  read(): Promise<boolean>;
  write(): Promise<void>;
  clear(): Promise<void>;
}

/** The consent as the app reads it: `undefined` until the stored value is read. */
export interface ConsentStore {
  given(): boolean | undefined;
  load(): Promise<void>;
  /** The person tapped Enable. Refused with a sign-in older than {@link FRESH_SIGN_IN_MS}. */
  grant(signedInAt: string | undefined, now: number): Promise<boolean>;
  /** Sign-out on this phone. */
  forget(): Promise<void>;
  subscribe(listener: () => void): () => void;
}

export function consentStore(storage: ConsentStorage): ConsentStore {
  let given: boolean | undefined;
  let loading: Promise<void> | undefined;
  /** Counts the person's Enable and sign-out, so a read from before either is dropped. */
  let changes = 0;
  const listeners = new Set<() => void>();
  const set = (value: boolean) => {
    if (given === value) return;
    given = value;
    for (const listener of listeners) listener();
  };
  return {
    given: () => given,
    load() {
      // A read that fails asks again: the phone never turns Remote control on without the stored consent. A read that
      // ends after a sign-out or an Enable is stale: it changes nothing.
      if (!loading) {
        const read = changes;
        loading = storage.read().then((value) => { if (read === changes) set(value); }, () => { if (read === changes) set(false); });
      }
      return loading;
    },
    async grant(signedInAt, now) {
      if (consentStep(false, signedInAt, now) !== "ask") return false;
      await storage.write();
      changes++;
      loading = Promise.resolve();
      set(true);
      return true;
    },
    async forget() {
      changes++;
      loading = Promise.resolve();
      set(false);
      await storage.clear();
    },
    subscribe(listener) {
      listeners.add(listener);
      return () => { listeners.delete(listener); };
    },
  };
}
