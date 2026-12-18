// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { HeldSessionNotice } from "./held-session-notice";

// The held-session notice at the top of Settings: who sees what, what each button sends, and what Dismiss keeps.

const core = { sessionEncryption: vi.fn(), setSessionEncryption: vi.fn() };
const kept = new Map<string, unknown>();
const opened = vi.fn();

vi.mock("react-native", () => {
  const view = ({ children }: { children?: ReactNode }) => createElement("div", null, children);
  return {
    Pressable: ({ children, onPress, disabled }: { children?: ReactNode; onPress?: () => void; disabled?: boolean }) => createElement("button", { onClick: onPress, disabled }, children),
    Text: view,
    View: view,
    StyleSheet: { create: (styles: unknown) => styles },
  };
});
vi.mock("@/auth", () => ({
  useCore: () => core,
  useStored: () => kept.get("api"),
}));
vi.mock("@/markdown", () => ({ open: (url: string) => opened(url) }));
vi.mock("@/theme", () => ({ font: {}, text: {}, useTheme: () => ({}) }));

const HELD_FROM = Date.UTC(2027, 0, 15, 12);
const company = (extra: object = {}) => ({ endToEnd: null, updatedAt: null, notice: { personal: false, heldFrom: HELD_FROM, waiting: true, adminChose: false, ...extra } });

let host: HTMLDivElement;
let root: Root;
let saved: string[] | undefined;

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  host = document.createElement("div");
  root = createRoot(host);
  saved = undefined;
  // One object, as `useStored`'s memo gives one per organization.
  kept.set("api", { load: () => saved, save: (value: string[]) => { saved = value; } });
  core.sessionEncryption.mockReset();
  core.setSessionEncryption.mockReset();
  opened.mockReset();
});
afterEach(() => {
  act(() => root.unmount());
  vi.unstubAllGlobals();
});

async function show(answer: unknown, admin: boolean) {
  core.sessionEncryption.mockResolvedValue(answer);
  await act(async () => root.render(createElement(HeldSessionNotice, { admin, org: "acme" })));
}

const buttons = () => [...host.querySelectorAll("button")].map((button) => button.textContent);
const press = async (label: string) => {
  const button = [...host.querySelectorAll("button")].find((b) => b.textContent === label);
  if (!button) throw new Error(`no ${label} button`);
  await act(async () => button.click());
};

it("asks an owner or admin to choose, with the date", async () => {
  await show(company(), true);
  expect(host.textContent).toContain(`From ${new Date(HELD_FROM).toLocaleDateString("en-GB", { day: "numeric", month: "long", year: "numeric" })}, Nexus servers will store your organization's remote control sessions`);
  expect(buttons()).toEqual(["Keep end-to-end encryption", "Start now", "Dismiss"]);
});

it("informs a member with the same text and no choice", async () => {
  await show(company({ heldFrom: null }), false);
  expect(host.textContent).toContain("Soon Nexus servers will store your organization's remote control sessions");
  expect(buttons()).toEqual(["Dismiss"]);
});

it("tells a personal account, with the privacy policy", async () => {
  await show({ endToEnd: null, notice: { personal: true, heldFrom: null, waiting: false, adminChose: false } }, true);
  expect(host.textContent).toContain("Nexus servers store your remote control sessions, encrypted at rest.");
  expect(buttons()).toEqual(["Read more in our privacy policy.", "Dismiss"]);
  await press("Read more in our privacy policy.");
  expect(opened).toHaveBeenCalledWith("https://github.com/nexus-xyz/nexus/blob/main/PRIVACY.md");
});

it("shows nothing when an admin kept end-to-end encryption", async () => {
  await show({ ...company({ adminChose: true }), endToEnd: true }, false);
  expect(host.textContent).toBe("");
});

it("shows nothing when Gateway sends no notice", async () => {
  await show({ endToEnd: false, updatedAt: null }, true);
  expect(host.textContent).toBe("");
});

it("Keep end-to-end encryption sends true, then hides", async () => {
  core.setSessionEncryption.mockResolvedValue({});
  await show(company(), true);
  await press("Keep end-to-end encryption");
  expect(core.setSessionEncryption).toHaveBeenCalledWith(true);
  expect(host.textContent).toBe("");
});

it("Start now sends false, then hides", async () => {
  core.setSessionEncryption.mockResolvedValue({});
  await show(company(), true);
  await press("Start now");
  expect(core.setSessionEncryption).toHaveBeenCalledWith(false);
  expect(host.textContent).toBe("");
});

it("keeps the notice and says so when the choice fails", async () => {
  core.setSessionEncryption.mockRejectedValue(new Error("403"));
  await show(company(), true);
  await press("Start now");
  expect(host.textContent).toContain("Nexus did not save your choice. Try again.");
  expect(buttons()).toContain("Start now");
});

it("Dismiss hides it on this phone only, and remembers it", async () => {
  await show(company(), true);
  await press("Dismiss");
  expect(core.setSessionEncryption).not.toHaveBeenCalled();
  expect(host.textContent).toBe("");
  expect(saved).toEqual([`company:${HELD_FROM}`]);
  act(() => root.unmount());
  root = createRoot(host);
  await show(company(), true);
  expect(host.textContent).toBe("");
});
