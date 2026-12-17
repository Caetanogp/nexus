import type { ServerConsent } from "@nexus/kit/session-server-protocol";
import type { Provider } from "./app-sign-in";

/**
 * The person's one "Enable Remote control on this phone?" consent. It is the gate for Gateway's session server: before
 * it, the phone reads and steers sessions through the sealed path and the device links; after it, through the session
 * server. It is kept on this phone only, and only the person's own tap sets it. Nothing Gateway answers sets or clears
 * it: signing out on this phone clears it, with the device key. "Not now" is kept too, so the prompt does not come back
 * on launch; the Remote control row in Settings turns it on or off.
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

const CONTINUE: Record<Provider, string> = { apple: "Continue with Apple", google: "Continue with Google", email: "Continue with email" };

export interface ConsentAlert {
  title: string;
  body: string;
  buttons: { text: string; style?: "cancel"; onPress?: () => void }[];
}

/**
 * The one prompt, for a step that is not `on`. `ask`: Enable grants. `sign_in_again`: the same person signs in again,
 * with the way they signed in (`provider`), else with one of `methods` (a sign-in from before the phone kept it). That
 * renews the sign-in in place and never signs out, so this phone keeps its device.
 */
export function consentAlert(step: Exclude<ConsentStep, "on">, provider: Provider | undefined, methods: Provider[], actions: {
  enable(): void;
  signInAgain(provider: Provider): void;
}): ConsentAlert {
  const notNow = { text: "Not now", style: "cancel" as const };
  if (step === "ask") {
    return {
      title: "Enable Remote control on this phone?",
      body: "Nexus servers store your sessions, encrypted at rest and in transit, so any device you sign in on can show and control them. Nexus staff can't read them except to keep the service running or when the law requires it.",
      buttons: [notNow, { text: "Enable", onPress: actions.enable }],
    };
  }
  const ways = provider ? [{ text: "Sign in again", onPress: () => actions.signInAgain(provider) }]
    : methods.map((method) => ({ text: CONTINUE[method], onPress: () => actions.signInAgain(method) }));
  return {
    title: "Sign in again to turn on Remote control",
    body: "Remote control needs a sign-in from the last 18 hours on this phone. You stay signed in, and this phone keeps its place in your devices.",
    buttons: [notNow, ...ways],
  };
}

/**
 * Whether to show the prompt on its own, at launch. Only this phone's own consent counts: Gateway's `acceptedAt` from an
 * earlier sign-in does not turn it on. The prompt waits for Gateway's answer (`server`): an end-to-end account stays
 * sealed and is never asked.
 */
export function shouldAsk(given: boolean | undefined, declined: boolean, server: ServerConsent | undefined): boolean {
  return given === false && !declined && server !== undefined && !server.endToEnd;
}

/** Off in Settings: no consent kept on this phone and no prompt on launch, then Gateway's record goes. Never a sign-out. */
export async function turnOff(store: Pick<ConsentStore, "decline">, withdraw: () => Promise<void>): Promise<void> {
  await store.decline();
  await withdraw();
}

/**
 * Where the consent is kept: the Keychain or the Android Keystore in the app (`remote-control-consent-store.ts`).
 * `on` (Enable), `declined` ("Not now", or Off in Settings), or nothing yet.
 */
export type KeptConsent = "on" | "declined" | undefined;

export interface ConsentStorage {
  read(): Promise<KeptConsent>;
  write(value: "on" | "declined"): Promise<void>;
  clear(): Promise<void>;
}

/** The consent as the app reads it: `undefined` until the stored value is read. */
export interface ConsentStore {
  given(): boolean | undefined;
  /** The person said no on this phone: the prompt does not come back on its own. Settings can still turn it on. */
  declined(): boolean;
  load(): Promise<void>;
  /** The person tapped Enable. Refused with a sign-in older than {@link FRESH_SIGN_IN_MS}. */
  grant(signedInAt: string | undefined, now: number): Promise<boolean>;
  /** "Not now", or Off in Settings: no consent, and no prompt on launch. */
  decline(): Promise<void>;
  /** Sign-out on this phone: the next person is asked. */
  forget(): Promise<void>;
  subscribe(listener: () => void): () => void;
}

export function consentStore(storage: ConsentStorage): ConsentStore {
  let kept: KeptConsent | "unread" = "unread";
  let loading: Promise<void> | undefined;
  /** Counts the person's choices and sign-out, so a read from before one is dropped. */
  let changes = 0;
  const listeners = new Set<() => void>();
  const set = (value: KeptConsent) => {
    if (kept === value) return;
    kept = value;
    for (const listener of listeners) listener();
  };
  /** The person's choice: kept now, and no read from before it counts. */
  const choose = async (value: KeptConsent, save: () => Promise<void>) => {
    changes++;
    loading = Promise.resolve();
    set(value);
    await save();
  };
  return {
    given: () => (kept === "unread" ? undefined : kept === "on"),
    declined: () => kept === "declined",
    load() {
      // A read that fails asks again: the phone never turns Remote control on without the stored consent. A read that
      // ends after the person's choice or a sign-out is stale: it changes nothing.
      if (!loading) {
        const read = changes;
        loading = storage.read().then((value) => { if (read === changes) set(value); }, () => { if (read === changes) set(undefined); });
      }
      return loading;
    },
    async grant(signedInAt, now) {
      if (consentStep(false, signedInAt, now) !== "ask") return false;
      await storage.write("on");
      await choose("on", async () => undefined);
      return true;
    },
    decline: () => choose("declined", () => storage.write("declined")),
    forget: () => choose(undefined, () => storage.clear()),
    subscribe(listener) {
      listeners.add(listener);
      return () => { listeners.delete(listener); };
    },
  };
}
