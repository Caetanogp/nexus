import { describe, expect, it, vi } from "vitest";
import {
  consentAccount, type ConsentAlert, consentAlert, consentStep, consentStore, type ConsentStorage, FRESH_SIGN_IN_MS, type KeptConsent,
  launchPrompt, promptConsent, shouldAsk, turnOff,
} from "./remote-control-consent";

const now = Date.parse("2026-12-16T12:00:00Z");
const ago = (ms: number) => new Date(now - ms).toISOString();

describe("consentStep", () => {
  it("asks with a sign-in from the last 18 hours, and asks for a sign-in otherwise", () => {
    expect(consentStep(false, ago(FRESH_SIGN_IN_MS - 60_000), now)).toBe("ask");
    expect(consentStep(false, ago(FRESH_SIGN_IN_MS), now)).toBe("sign_in_again");
    // A sign-in kept before the phone recorded its time, or one dated in the future.
    expect(consentStep(false, undefined, now)).toBe("sign_in_again");
    expect(consentStep(false, ago(-60_000), now)).toBe("sign_in_again");
  });

  it("keeps consent already given, however old the sign-in", () => {
    expect(consentStep(true, ago(FRESH_SIGN_IN_MS * 10), now)).toBe("on");
  });
});

describe("consentAlert", () => {
  const actions = () => ({ enable: vi.fn(), signInAgain: vi.fn() });
  const press = (alert: ReturnType<typeof consentAlert>, text: string) => alert.buttons.find((button) => button.text === text)?.onPress?.();

  it("enables with a fresh sign-in", () => {
    const act = actions();
    press(consentAlert("ask", "google", ["google", "email"], act), "Enable");
    expect(act.enable).toHaveBeenCalled();
  });

  it("signs in again the way the person signed in, else offers each way", () => {
    const act = actions();
    const known = consentAlert("sign_in_again", "apple", ["apple", "google", "email"], act);
    expect(known.buttons.map((button) => button.text)).toEqual(["Not now", "Sign in again"]);
    press(known, "Sign in again");
    expect(act.signInAgain).toHaveBeenLastCalledWith("apple");

    const unknown = consentAlert("sign_in_again", undefined, ["google", "email"], act);
    expect(unknown.buttons.map((button) => button.text)).toEqual(["Not now", "Continue with Google", "Continue with email"]);
    press(unknown, "Continue with email");
    expect(act.signInAgain).toHaveBeenLastCalledWith("email");
  });
});

const ACCOUNT = consentAccount({ gateway: "https://gateway.test/", tenant: "ten_a", user: "usr_1" })!;
const OTHER_ORG = consentAccount({ gateway: "https://gateway.test", tenant: "ten_b", user: "usr_1" })!;

/** The Keychain item: each account's answer. `stored` is the signed-in account's. */
function memory(stored: KeptConsent = undefined, failRead = false) {
  const storage = {
    values: new Map<string, KeptConsent>(stored ? [[ACCOUNT, stored]] : []),
    get value() { return storage.values.get(ACCOUNT); },
    read: vi.fn(async (account: string): Promise<KeptConsent> => { if (failRead) throw new Error("Keychain locked"); return storage.values.get(account); }),
    write: vi.fn(async (account: string, value: "on" | "declined") => { storage.values.set(account, value); }),
    clear: vi.fn(async () => { storage.values.clear(); }),
  };
  return storage;
}

/** A store signed in to {@link ACCOUNT}. */
function signedIn(storage: ConsentStorage) {
  const store = consentStore(storage);
  store.setAccount(ACCOUNT);
  return store;
}

describe("consentStore", () => {
  it("is unknown until read, then follows what this phone stored", async () => {
    const store = signedIn(memory("on"));
    expect(store.given()).toBeUndefined();
    await store.load();
    expect(store.given()).toBe(true);
  });

  it("asks again in another organization, and records nothing until signed in to one", async () => {
    const storage = memory("on");
    const store = consentStore(storage);
    expect(await store.grant(ago(60_000), now)).toBe(false);
    store.setAccount(ACCOUNT);
    await store.load();
    expect(store.given()).toBe(true);
    // The switch drops the answer at once, before the new organization's client exists.
    store.setAccount(OTHER_ORG);
    expect(store.given()).toBeUndefined();
    await store.load();
    expect(store.given()).toBe(false);
    expect(store.declined()).toBe(false);
    await store.decline();
    expect(storage.values.get(OTHER_ORG)).toBe("declined");
    expect(storage.values.get(ACCOUNT)).toBe("on");
  });

  it("reads a failed Keychain read as no consent", async () => {
    const store = signedIn(memory("on", true));
    await store.load();
    expect(store.given()).toBe(false);
    expect(store.declined()).toBe(false);
  });

  it("keeps \"Not now\" across launches, and a later Enable replaces it", async () => {
    const storage = memory();
    await signedIn(storage).decline();
    const relaunched = signedIn(storage);
    await relaunched.load();
    expect(relaunched.given()).toBe(false);
    expect(relaunched.declined()).toBe(true);

    expect(await relaunched.grant(ago(60_000), now)).toBe(true);
    expect(storage.value).toBe("on");
    expect(relaunched.declined()).toBe(false);
  });

  it("stores the person's Enable only with a fresh sign-in, and tells its listeners", async () => {
    const storage = memory();
    const store = signedIn(storage);
    await store.load();
    const heard = vi.fn();
    store.subscribe(heard);

    expect(await store.grant(ago(FRESH_SIGN_IN_MS + 1), now)).toBe(false);
    expect(storage.write).not.toHaveBeenCalled();
    expect(store.given()).toBe(false);

    expect(await store.grant(ago(60_000), now)).toBe(true);
    expect(storage.value).toBe("on");
    expect(store.given()).toBe(true);
    expect(heard).toHaveBeenCalledTimes(1);
  });

  it("forgets on sign-out, even when a read from before it ends later", async () => {
    const storage = memory("on");
    let finish: (value: KeptConsent) => void = () => undefined;
    storage.read.mockImplementationOnce(() => new Promise<KeptConsent>((resolve) => { finish = resolve; }));
    const store = signedIn(storage);
    const reading = store.load();
    await store.forget();
    finish("on");
    await reading;
    expect(storage.value).toBeUndefined();
    expect(store.given()).toBe(false);
    expect(store.declined()).toBe(false);
  });
});

describe("shouldAsk", () => {
  const sealed = { acceptedAt: null, endToEnd: true };
  const open = { acceptedAt: null, endToEnd: false };

  it("never asks an end-to-end account, nor before Gateway answers", () => {
    expect(shouldAsk(false, false, sealed)).toBe(false);
    expect(shouldAsk(false, false, undefined)).toBe(false);
    expect(shouldAsk(false, false, open)).toBe(true);
  });

  it("asks when Gateway kept an earlier consent but this phone has none", () => {
    expect(shouldAsk(false, false, { acceptedAt: now - 60_000, endToEnd: false })).toBe(true);
  });

  it("does not ask again after \"Not now\", with consent, or before the phone read its own", () => {
    expect(shouldAsk(false, true, open)).toBe(false);
    expect(shouldAsk(true, false, open)).toBe(false);
    expect(shouldAsk(undefined, false, open)).toBe(false);
  });
});

describe("promptConsent", () => {
  it("shows the storage disclosure after Sign in again, and grants only on Enable", async () => {
    const shown: ConsentAlert[] = [];
    const grant = vi.fn();
    const renewedAt = new Date(now).toISOString();
    promptConsent("sign_in_again", undefined, {
      provider: "google",
      methods: [],
      show: (alert) => { shown.push(alert); },
      grant,
      signInAgain: async () => true,
      failed: () => undefined,
      now: () => renewedAt,
    });
    shown[0].buttons.find((button) => button.text === "Sign in again")!.onPress!();
    await vi.waitFor(() => expect(shown).toHaveLength(2));
    expect(shown[1].title).toBe("Enable Remote control on this phone?");
    expect(grant).not.toHaveBeenCalled();
    shown[1].buttons.find((button) => button.text === "Enable")!.onPress!();
    expect(grant).toHaveBeenCalledWith(renewedAt);
  });
});

describe("launchPrompt", () => {
  it("asks Gateway again after it did not answer, and decides once it did", async () => {
    const prompt = launchPrompt();
    const decide = vi.fn();
    await prompt.run(async () => { throw new Error("offline"); }, decide);
    await prompt.run(async () => undefined, decide);
    expect(decide).not.toHaveBeenCalled();
    const open = { acceptedAt: null, endToEnd: false };
    await prompt.run(async () => open, decide);
    await prompt.run(async () => open, decide);
    expect(decide).toHaveBeenCalledTimes(1);
    expect(decide).toHaveBeenCalledWith(open);
  });
});

describe("turnOff", () => {
  it("drops the consent on this phone, then withdraws it on Gateway", async () => {
    const storage = memory("on");
    const store = signedIn(storage);
    await store.load();
    const withdraw = vi.fn(async () => {
      // Gateway hears of it only after this phone stopped using it.
      expect(store.given()).toBe(false);
    });
    await turnOff(store, withdraw);
    expect(withdraw).toHaveBeenCalledTimes(1);
    expect(storage.value).toBe("declined");
    expect(store.declined()).toBe(true);
  });
});
