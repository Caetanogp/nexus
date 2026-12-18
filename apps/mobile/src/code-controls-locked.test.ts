// @vitest-environment happy-dom
import { act, createElement, useState, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { CONFIRM_HREF, UNCONFIRMED_TEXT } from "./code-sessions";

// An open session that is locked says why. An unconfirmed approver: the lists' words and their Confirm action. A key
// copy still on its way: the session's own words, with nothing to confirm.

const nav = vi.hoisted(() => ({ push: vi.fn() }));
vi.mock("expo-router", () => ({ router: nav }));
vi.mock("react-native", () => {
  type Props = { children?: ReactNode; testID?: string; onPress?: () => void; accessibilityLabel?: string };
  const view = ({ children, testID }: Props) => createElement("div", { "data-testid": testID }, children);
  const Pressable = ({ children, testID, onPress, accessibilityLabel }: Props) => createElement("button", { "data-testid": testID, "aria-label": accessibilityLabel, onClick: onPress }, children);
  return { Pressable, ScrollView: view, Text: view, View: view, StyleSheet: { create: <T,>(styles: T) => styles, hairlineWidth: 1 } };
});
vi.mock("./auth", () => ({ useAuth: () => ({}) }));
vi.mock("./conversation-composer", () => ({ Composer: ({ children }: { children?: ReactNode }) => createElement("div", null, children) }));
vi.mock("./composer-controls", () => ({ ComposerSend: () => null, composerControls: {}, INPUT_PAD: 0 }));
vi.mock("./controls", () => ({ TextInput: () => createElement("input") }));
vi.mock("./haptics", () => ({ haptic: vi.fn() }));
vi.mock("./icon", () => ({ Icon: () => null }));
vi.mock("./markdown", () => ({ Markdown: () => null }));
vi.mock("./nav-row", () => ({ SessionMark: () => null }));
vi.mock("./theme", () => ({ font: {}, mono: "", text: {}, useTheme: () => ({}) }));
vi.mock("./use-code-control", () => ({ useCodeControl: vi.fn() }));
vi.mock("./use-code-draft", () => ({ useCodeDraft: (_store: unknown, unsent: string) => useState(unsent), useCodeStores: vi.fn() }));
vi.mock("./use-now", () => ({ useNow: () => 0 }));

const { CodeControlForm } = await import("./code-controls");

const control = {
  control: { kind: "ready" }, delivery: { kind: "idle" }, stop: { kind: "idle" }, viewKey: 0,
  canStopChecking: () => false, stopChecking: () => undefined, submit: vi.fn(), retry: vi.fn(), canCancel: () => false, cancel: vi.fn(), recheck: vi.fn(), attachWaits: () => undefined,
};
let host: HTMLDivElement;
let root: Root;
beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  nav.push.mockClear();
  host = document.createElement("div");
  root = createRoot(host);
});
afterEach(async () => {
  await act(async () => root.unmount());
  vi.unstubAllGlobals();
});

async function show(props: { unlocked?: boolean; checkingKey?: boolean; unconfirmed?: string }) {
  await act(async () => root.render(createElement(CodeControlForm, { events: [], running: false, unlocked: false, bottom: 0, control: control as never, ...props })));
}
const confirm = () => host.querySelector<HTMLButtonElement>('[data-testid="code-control-confirm"]');

it("names the unconfirmed approver as the lists do, and opens their confirm step", async () => {
  await show({ unconfirmed: "Mac" });
  expect(host.textContent).toContain(UNCONFIRMED_TEXT);
  expect(confirm()?.textContent).toContain("Confirm Mac");
  expect(confirm()?.getAttribute("aria-label")).toBe(`${UNCONFIRMED_TEXT} Confirm Mac`);
  expect(host.textContent).not.toContain("current key");
  await act(async () => confirm()!.click());
  expect(nav.push).toHaveBeenCalledWith(CONFIRM_HREF);

  // Still checking the key: the approver is why it will not open.
  await show({ unconfirmed: "Mac", checkingKey: true });
  expect(confirm()?.textContent).toContain("Confirm Mac");
  expect(host.textContent).not.toContain("Opening the session’s key…");
  // An approver with no name: the lists' fallback.
  await show({ unconfirmed: " " });
  expect(confirm()?.textContent).toContain("Confirm the approving device");
  // Unlocked: nothing to confirm here.
  await show({ unconfirmed: "Mac", unlocked: true });
  expect(confirm()).toBeNull();
  expect(host.textContent).not.toContain(UNCONFIRMED_TEXT);
});

it("keeps its own words while the key copy is on its way, with no Confirm action", async () => {
  await show({ checkingKey: true });
  expect(host.textContent).toContain("Opening the session’s key…");
  await show({});
  expect(host.textContent).toContain("This phone needs the session’s current key.");
  expect(host.textContent).not.toContain(UNCONFIRMED_TEXT);
  expect(confirm()).toBeNull();
});
