import { describe, expect, it, vi } from "vitest";
import { createCoreClient } from "./core-client";
import { answersHeldNotice, companyHeldText, heldSessionNotice, PRIVACY_POLICY_URL, readSessionEncryption, type SessionEncryption } from "./held-sessions";

const DATE = (at: number) => new Date(at).toISOString().slice(0, 10);
const HELD_FROM = Date.UTC(2027, 0, 15);

function state(notice: Partial<NonNullable<SessionEncryption["notice"]>> | null, endToEnd: boolean | null = null): SessionEncryption {
  return notice === null ? { endToEnd } : { endToEnd, notice: { personal: false, heldFrom: HELD_FROM, waiting: true, adminChose: false, ...notice } };
}

describe("heldSessionNotice", () => {
  it("asks an owner or admin of a company organization to choose", () => {
    const shown = heldSessionNotice(state({}), true, DATE);
    expect(shown).toEqual({ kind: "decide", key: `company:${HELD_FROM}`, text: companyHeldText(HELD_FROM, DATE) });
    expect(shown?.text).toBe("From 2027-01-15, Nexus servers will store your organization's remote control sessions, encrypted at rest. This lets you read and steer sessions from any device, even when the computer is asleep. Organizations that keep end-to-end encryption are not affected: Nexus servers store none of their sessions.");
  });

  it("informs a member of a company organization, with the same text", () => {
    const shown = heldSessionNotice(state({}), false, DATE);
    expect(shown?.kind).toBe("inform");
    expect(shown?.text).toBe(companyHeldText(HELD_FROM, DATE));
  });

  it("tells a personal account, with the privacy policy", () => {
    expect(heldSessionNotice(state({ personal: true, heldFrom: null }), true, DATE)).toEqual({
      kind: "personal",
      key: "personal",
      text: "Nexus servers store your remote control sessions, encrypted at rest. Organizations that keep end-to-end encryption are not affected.",
      link: PRIVACY_POLICY_URL,
    });
  });

  it("shows nothing when an admin kept end-to-end encryption, or when Gateway sent no notice", () => {
    for (const admin of [true, false]) {
      expect(heldSessionNotice(state({ adminChose: true }, true), admin, DATE)).toBeNull();
      expect(heldSessionNotice(state(null), admin, DATE)).toBeNull();
      expect(heldSessionNotice(undefined, admin, DATE)).toBeNull();
    }
  });

  it("shows nothing to an admin who chose to start now, and still informs members", () => {
    expect(heldSessionNotice(state({ adminChose: true }, false), true, DATE)).toBeNull();
    expect(heldSessionNotice(state({ adminChose: true }, false), false, DATE)?.kind).toBe("inform");
  });

  it("says soon when Gateway has no date yet, under its own key", () => {
    const shown = heldSessionNotice(state({ heldFrom: null }), true, DATE);
    expect(shown?.key).toBe("company:soon");
    expect(shown?.text.startsWith("Soon Nexus servers will store")).toBe(true);
  });
});

describe("readSessionEncryption", () => {
  it("reads the notice", () => {
    expect(readSessionEncryption({ endToEnd: false, updatedAt: 1, notice: { personal: false, heldFrom: HELD_FROM, waiting: true, adminChose: false } })).toEqual(state({}, false));
  });

  it("treats an absent or broken notice as none", () => {
    expect(readSessionEncryption({ endToEnd: true })).toEqual({ endToEnd: true });
    expect(readSessionEncryption({ endToEnd: null, notice: { heldFrom: 1 } })).toEqual({ endToEnd: null });
    expect(readSessionEncryption({ notice: { personal: true, heldFrom: "soon" } })).toEqual({ endToEnd: null, notice: { personal: true, heldFrom: null, waiting: false, adminChose: false } });
    expect(readSessionEncryption(null)).toBeUndefined();
    expect(readSessionEncryption("x")).toBeUndefined();
  });
});

it("only owners and admins answer the notice", () => {
  expect([answersHeldNotice("owner"), answersHeldNotice("admin"), answersHeldNotice("member"), answersHeldNotice(undefined)]).toEqual([true, true, false, false]);
});

it("reads and sets the choice on Gateway's route", async () => {
  const fetch = vi.fn(async (_url: string, init?: RequestInit) => new Response(init?.method === "PUT" ? "{}" : JSON.stringify({ endToEnd: null, notice: { personal: false, heldFrom: null, waiting: true, adminChose: false } }), { status: 200, headers: { "content-type": "application/json" } }));
  const core = createCoreClient({ baseUrl: "https://gateway.test", apiKey: "k", fetch: fetch as unknown as typeof globalThis.fetch });
  expect((await core.sessionEncryption())?.notice?.waiting).toBe(true);
  await core.setSessionEncryption(true);
  await core.setSessionEncryption(false);
  const calls = fetch.mock.calls.map(([url, init]) => [String(url), init?.method ?? "GET", init?.body ?? null]);
  expect(calls).toEqual([
    ["https://gateway.test/v1/orgs/session-encryption", "GET", null],
    ["https://gateway.test/v1/orgs/session-encryption", "PUT", JSON.stringify({ endToEnd: true })],
    ["https://gateway.test/v1/orgs/session-encryption", "PUT", JSON.stringify({ endToEnd: false })],
  ]);
});
