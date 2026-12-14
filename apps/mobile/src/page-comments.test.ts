// @vitest-environment happy-dom
import type { PageComment } from "@nexus/kit";
import { act, createElement, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const sent = vi.hoisted(() => [] as unknown[]);
const hidden = vi.hoisted(() => ({ list: [] as { key: string; label: string; hiddenAt: string; report?: string; unsent?: unknown; aliases?: string[] }[] }));

type Props = { children?: ReactNode; onPress?: () => void; accessibilityLabel?: string; testID?: string };
vi.mock("react-native", () => ({
  View: ({ children }: Props) => createElement("div", null, children),
  Text: ({ children }: Props) => createElement("span", null, children),
  ScrollView: ({ children }: Props) => createElement("div", null, children),
  Pressable: ({ children, onPress, accessibilityLabel, testID }: Props) =>
    createElement("button", { onClick: onPress, "aria-label": accessibilityLabel, "data-testid": testID }, children),
  StyleSheet: { create: <T,>(styles: T) => styles },
  Keyboard: { addListener: () => ({ remove: () => undefined }) },
  useWindowDimensions: () => ({ height: 800, fontScale: 1 }),
}));
const wire = vi.hoisted(() => ({ fail: false, members: [] as { email?: string; name?: string }[], toasts: [] as { text: string; action?: { label: string; onPress: () => void } }[] }));
vi.mock("@/auth", () => ({
  useArtifacts: () => ({}),
  useCore: () => ({
    sendFeedback: async (body: unknown) => {
      sent.push(body);
      if (wire.fail) throw new TypeError("Network request failed");
      return { sent: true };
    },
    members: async () => ({ members: wire.members }),
  }),
}));
vi.mock("@/sheet", () => ({
  Sheet: ({ visible, children }: { visible: boolean; children: ReactNode }) => (visible ? createElement("div", { role: "dialog" }, children) : null),
  SheetRow: ({ label, onPress }: { label: string; onPress: () => void }) => createElement("button", { onClick: onPress }, label),
}));
vi.mock("@/use-hidden-authors", () => ({
  useHiddenAuthors: () => ({
    hidden: hidden.list,
    hide: (entry: { key: string; label: string; hiddenAt: string }) => { hidden.list = [...hidden.list, entry]; },
    unhide: (key: string) => { hidden.list = hidden.list.filter((e) => e.key !== key); },
  }),
  hiddenAuthors: {
    current: () => hidden.list,
    change: (edit: (list: typeof hidden.list) => typeof hidden.list) => { hidden.list = edit(hidden.list); },
  },
}));
vi.mock("@/reporting", () => ({ device: { appVersion: "1.0.0", appBuild: "1", platform: "ios", osVersion: "26.1" } }));
vi.mock("@/controls", () => ({ TextInput: () => null }));
vi.mock("@/icon", () => ({ Icon: () => null }));
vi.mock("@/haptics", () => ({ haptic: () => undefined }));
vi.mock("@/toast", () => ({ useToast: () => (toast: (typeof wire.toasts)[number]) => void wire.toasts.push(toast) }));
vi.mock("@/theme", () => ({ font: {}, text: {}, useTheme: () => ({}) }));
vi.mock("@/text-size", () => ({ ACCESSIBILITY_FONT_SCALE: 2, CHROME_FONT_SCALE: 1.3, isAccessibilitySize: () => false }));

const { PageCommentsSheet } = await import("./page-comments");

const comment = (id: string, author: string, mine: boolean): PageComment => ({ id, pageId: "pag_1", author, mine, body: `${author} wrote ${id}`, version: 1, createdAt: "2026-12-09T10:00:00Z" });

let host: HTMLDivElement;
let root: Root;
beforeEach(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
  sent.length = 0;
  hidden.list = [];
  wire.fail = false;
  wire.members = [];
  wire.toasts = [];
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

const render = (comments: PageComment[]) =>
  act(() => root.render(createElement(PageCommentsSheet, { pageId: "pag_1", visible: true, comments, owner: false, onChanged: async () => undefined, onClose: () => undefined })));
const button = (text: string) => [...host.querySelectorAll("button")].find((b) => b.textContent === text);

describe("a page's comments", () => {
  it("offers Report only on someone else's comment", () => {
    render([comment("pcm_1", "Me", true)]);
    expect(host.querySelector("[data-testid=comment-more]")).toBeNull();
    render([comment("pcm_1", "Me", true), comment("pcm_2", "Bo", false)]);
    const more = host.querySelectorAll("[data-testid=comment-more]");
    expect(more).toHaveLength(1);
    expect(more[0]!.getAttribute("aria-label")).toBe("More for Bo comment");
  });

  it("reports a comment with its words and author", async () => {
    render([comment("pcm_2", "Bo", false)]);
    act(() => (host.querySelector("[data-testid=comment-more]") as HTMLButtonElement).click());
    act(() => button("Report")!.click());
    await act(async () => button("Offensive or harmful")!.click());
    expect(sent).toHaveLength(1);
    expect(sent[0]).toMatchObject({ category: "report", answer: { reason: "offensive", text: "Bo wrote pcm_2" } });
    expect((sent[0] as { message: string }).message).toContain("Kind: comment\nId: pcm_2\nPage: pag_1");
  });

  it("hides comments from a person and tells the team", async () => {
    render([comment("pcm_2", "Bo", false)]);
    act(() => (host.querySelector("[data-testid=comment-more]") as HTMLButtonElement).click());
    await act(async () => button("Hide comments from this person")!.click());
    expect(hidden.list.map((e) => e.key)).toEqual(["person:bo"]);
    expect(hidden.list[0]).toMatchObject({ report: "sent" });
    expect(sent[0]).toMatchObject({ category: "report", answer: { reason: "other" } });
    expect((sent[0] as { message: string }).message).toContain("Reason: blocked");
  });

  it("keys a commenter who is a member by email, so their shares are hidden too", async () => {
    wire.members = [{ email: "bo@acme.example", name: "Bo" }];
    render([comment("pcm_2", "Bo", false)]);
    await act(async () => (host.querySelector("[data-testid=comment-more]") as HTMLButtonElement).click());
    await act(async () => button("Hide comments from this person")!.click());
    expect(hidden.list[0]).toMatchObject({ key: "person:bo@acme.example", aliases: ["person:bo"] });
  });

  it("still hides when the report fails, says it did not send, and sends it again on Try again", async () => {
    wire.fail = true;
    render([comment("pcm_2", "Bo", false)]);
    act(() => (host.querySelector("[data-testid=comment-more]") as HTMLButtonElement).click());
    await act(async () => button("Hide comments from this person")!.click());
    expect(hidden.list[0]).toMatchObject({ key: "person:bo", report: "failed", unsent: { kind: "comment", id: "pcm_2" } });
    const failed = wire.toasts.find((t) => t.action?.label === "Try again")!;
    expect(failed.text).toMatch(/could not be sent/);
    wire.fail = false;
    await act(async () => failed.action!.onPress());
    expect(sent).toHaveLength(2);
    expect(hidden.list[0]).toMatchObject({ report: "sent" });
    expect(hidden.list[0]!.unsent).toBeUndefined();
  });
});
