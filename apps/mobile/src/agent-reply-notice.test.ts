// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { AgentMessage } from "@nexus/kit";
import { AgentReply } from "./agent-reply";

// A notice or insight is Markdown, as an answer is: the phone shows it formatted, never its raw asterisks.

vi.mock("react-native", () => {
  const view = ({ children }: { children?: ReactNode }) => createElement("div", null, children);
  return {
    ActivityIndicator: () => null,
    Pressable: ({ children, onPress }: { children?: ReactNode; onPress?: () => void }) => createElement("button", { onClick: onPress }, children),
    Text: view, View: view,
    Linking: { openURL: vi.fn(async () => undefined) },
    StyleSheet: { create: (styles: unknown) => styles, hairlineWidth: 1 },
  };
});
vi.mock("expo-web-browser", () => ({ openBrowserAsync: vi.fn() }));
vi.mock("@/build-hosts", () => ({ BUILD_HOSTS: {} }));
vi.mock("@/auth", () => ({ useAuth: () => ({ org: "acme" }), useCore: () => ({}), useStored: () => ({ load: () => undefined, save: () => undefined }) }));
vi.mock("@/use-assistant-name", () => ({ useAssistantName: () => "Nexus" }));
vi.mock("@/markdown", () => ({ Markdown: ({ source }: { source: string }) => createElement("article", null, source), open: vi.fn() }));
vi.mock("@/messages", () => ({ messageStyles: {} }));
vi.mock("@/provider-mark", () => ({ ProviderMark: () => null }));
vi.mock("@/thread-cards", () => ({ SessionCard: () => null }));
vi.mock("@/text-card", () => ({ TextCard: () => null }));
vi.mock("@/connect-card", () => ({ ConnectCard: () => null }));
vi.mock("@/controls", () => ({ TextInput: () => null }));
vi.mock("@/icon", () => ({ Icon: () => null }));
vi.mock("@/haptics", () => ({ haptic: vi.fn() }));
vi.mock("@/theme", () => ({ font: {}, mono: "mono", text: {} }));

const DISCOVER = "**Discover**: what Nexus can do here.\n\n**Answers**: replies in the thread.\n- `what changed today?`";
let host: HTMLDivElement;
let root: Root;

beforeEach(() => {
  host = document.createElement("div");
  root = createRoot(host);
});
afterEach(() => act(() => root.unmount()));

function show(message: AgentMessage) {
  act(() => root.render(createElement(AgentReply, { message, theme: {} as never, name: "Nexus" } as never)));
}

it("renders a notice's text as Markdown", () => {
  show({ kind: "notice", topic: "discover", state: "shown", text: DISCOVER } as AgentMessage);
  expect(host.querySelector("article")?.textContent).toBe(DISCOVER);
});

it("renders an insight's text as Markdown", () => {
  show({ kind: "insight", text: "**Heads up**: the deploy is late." } as AgentMessage);
  expect(host.querySelector("article")?.textContent).toBe("**Heads up**: the deploy is late.");
});
