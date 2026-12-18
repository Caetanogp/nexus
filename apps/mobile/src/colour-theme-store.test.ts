import { beforeEach, expect, it, vi } from "vitest";
import type { AccountTheme, ThemeChoice } from "@nexus/kit";

const disk = vi.hoisted(() => new Map<string, string>());
vi.mock("expo-sqlite/kv-store", () => ({
  default: {
    getItemSync: (key: string) => disk.get(key) ?? null,
    setItemAsync: async (key: string, value: string) => void disk.set(key, value),
    removeItemAsync: async (key: string) => void disk.delete(key),
    getAllKeysSync: () => [...disk.keys()],
    setItemSync: (key: string, value: string) => void disk.set(key, value),
    removeItemSync: (key: string) => void disk.delete(key),
  },
  SQLiteStorage: class {},
}));
vi.mock("./development", () => ({ DEVELOPMENT_GATEWAY: undefined }));

/** A Gateway that keeps one account's theme, and counts its calls. */
function gateway(start: AccountTheme, refuse?: (choice: ThemeChoice) => boolean) {
  let account = start;
  const calls = { reads: 0, writes: 0 };
  return {
    calls,
    get account() {
      return account;
    },
    set account(next: AccountTheme) {
      account = next;
    },
    myTheme: async () => {
      calls.reads++;
      return account;
    },
    setMyTheme: async (choice: ThemeChoice) => {
      calls.writes++;
      if (refuse?.(choice)) throw Object.assign(new Error("the theme changed since you read it"), { status: 412 });
      account = { ...choice, version: account.version + 1 };
      return account;
    },
  };
}

async function fresh() {
  vi.resetModules();
  return import("./colour-theme-store");
}

beforeEach(() => disk.clear());

it("wears the account's choice and keeps it on the phone for the next launch", async () => {
  const store = await fresh();
  await store.readAccount(gateway({ selected: "harbor", imported: [], version: 3 }));
  expect(store.colourThemeState().worn?.dark?.["nx-bg"]).toBe("#121b25");
  expect((await fresh()).colourThemeState().choice.selected).toBe("harbor");
});

it("saves a pick to the account while the phone syncs", async () => {
  const store = await fresh();
  const server = gateway({ selected: "nexus", imported: [], version: 1 });
  expect(await store.pickColourTheme("paper", server)).toBe("saved");
  expect(server.account).toMatchObject({ selected: "paper", version: 2 });
});

it("wears the account's copy when another device saved first", async () => {
  const store = await fresh();
  const server = gateway({ selected: "graphite", imported: [], version: 5 }, () => true);
  expect(await store.pickColourTheme("paper", server)).toBe("stale");
  expect(store.colourThemeState().choice.selected).toBe("graphite");
});

it("keeps the newest of two quick picks, and saves it with the version the first save answered", async () => {
  const store = await fresh();
  const server = gateway({ selected: "nexus", imported: [], version: 1 });
  // The first save answers late: it is held until the second pick has been made.
  let release: () => void = () => undefined;
  const held = new Promise<void>((resolve) => (release = resolve));
  const setMyTheme = server.setMyTheme;
  const sent: string[] = [];
  const client = {
    myTheme: server.myTheme,
    setMyTheme: async (choice: ThemeChoice) => {
      sent.push(choice.selected);
      if (sent.length === 1) await held;
      return setMyTheme(choice);
    },
  };
  const first = store.pickColourTheme("paper", client);
  // The first save is on its way before the second pick, as with two taps.
  await vi.waitFor(() => expect(sent).toEqual(["paper"]));
  const second = store.pickColourTheme("harbor", client);
  expect(store.colourThemeState().choice.selected).toBe("harbor");
  release();
  expect(await first).toBe("saved");
  expect(await second).toBe("saved");
  expect(sent).toEqual(["paper", "harbor"]);
  expect(server.account).toMatchObject({ selected: "harbor", version: 3 });
  expect(store.colourThemeState().choice.selected).toBe("harbor");
});

it("sends only the newest pick when several wait behind a slow save", async () => {
  const store = await fresh();
  const server = gateway({ selected: "nexus", imported: [], version: 1 });
  let release: () => void = () => undefined;
  const held = new Promise<void>((resolve) => (release = resolve));
  const setMyTheme = server.setMyTheme;
  const sent: string[] = [];
  const client = {
    myTheme: server.myTheme,
    setMyTheme: async (choice: ThemeChoice) => {
      sent.push(choice.selected);
      if (sent.length === 1) await held;
      return setMyTheme(choice);
    },
  };
  const paper = store.pickColourTheme("paper", client);
  await vi.waitFor(() => expect(sent).toEqual(["paper"]));
  // Two more picks while the first save waits: only the newest goes out.
  const picks = [paper, store.pickColourTheme("graphite", client), store.pickColourTheme("harbor", client)];
  release();
  expect(await Promise.all(picks)).toEqual(["saved", "kept", "saved"]);
  expect(sent).toEqual(["paper", "harbor"]);
  expect(store.colourThemeState().choice.selected).toBe("harbor");
});

it("never reads or writes the account with sync off, and keeps the phone's own choice", async () => {
  const store = await fresh();
  const server = gateway({ selected: "harbor", imported: [], version: 2 });
  await store.setColourThemeSync(false, server);
  expect(await store.pickColourTheme("paper", server)).toBe("kept");
  await store.readAccount(server);
  expect(server.calls).toEqual({ reads: 0, writes: 0 });
  expect(store.colourThemeState().choice.selected).toBe("paper");
  expect((await fresh()).colourThemeState().sync).toBe(false);
});

it("takes the account's copy when sync comes back on", async () => {
  const store = await fresh();
  const server = gateway({ selected: "harbor", imported: [], version: 2 });
  await store.setColourThemeSync(false, server);
  await store.pickColourTheme("paper", server);
  await store.setColourThemeSync(true, server);
  expect(store.colourThemeState().choice.selected).toBe("harbor");
  expect(server.calls.writes).toBe(0);
});

it("wears Nexus's look after sign-out, on screen and at the next launch", async () => {
  const store = await fresh();
  await store.readAccount(gateway({ selected: "harbor", imported: [], version: 3 }));
  store.forgetAccountTheme();
  expect(store.colourThemeState().choice.selected).toBe("nexus");
  expect(store.colourThemeState().worn).toBeUndefined();
  expect(store.colourThemeState().sync).toBe(true);
  expect((await fresh()).colourThemeState().choice.selected).toBe("nexus");
});

it("drops an answer for the old sign-in that lands after sign-out", async () => {
  const store = await fresh();
  const server = gateway({ selected: "harbor", imported: [], version: 3 });
  let release: () => void = () => undefined;
  const held = new Promise<void>((resolve) => (release = resolve));
  const client = {
    myTheme: async () => {
      await held;
      return server.myTheme();
    },
    setMyTheme: server.setMyTheme,
  };
  const reading = store.readAccount(client);
  store.forgetAccountTheme();
  release();
  await reading;
  expect(store.colourThemeState().choice.selected).toBe("nexus");
});

it("keeps this phone's own choice at sign-out when it does not sync", async () => {
  const store = await fresh();
  const server = gateway({ selected: "harbor", imported: [], version: 2 });
  await store.setColourThemeSync(false, server);
  await store.pickColourTheme("paper", server);
  store.forgetAccountTheme();
  expect(store.colourThemeState().choice.selected).toBe("paper");
  expect(store.colourThemeState().sync).toBe(false);
  expect((await fresh()).colourThemeState().choice.selected).toBe("paper");
});

it("gives an account that never chose the phone's own choice", async () => {
  const store = await fresh();
  const server = gateway({ selected: "nexus", imported: [], version: 0 });
  await store.setColourThemeSync(false, server);
  await store.pickColourTheme("paper", server);
  await store.setColourThemeSync(true, server);
  expect(server.account).toMatchObject({ selected: "paper", version: 1 });
});
