// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CoreError, type CloudMachine } from "@nexus/kit";
import { CloudDesktopRow } from "./cloud-desktop-row";
import { ASK_FOR_PULL, ASK_TO_FIX, type SessionOutput } from "./session-output";
import { SessionOutputSummary } from "./session-output-summary";
import { CloudLinkProblem } from "./session-preview";

// The Summary on a finished session's screen: what it shows, and what each control opens.

const fixture = vi.hoisted(() => ({ browse: vi.fn(), openURL: vi.fn(), viewer: vi.fn() }));
vi.mock("react-native", () => {
  const view = ({ children, accessibilityLabel }: { children?: ReactNode; accessibilityLabel?: string }) => createElement("div", { "aria-label": accessibilityLabel }, children);
  return {
    ActivityIndicator: () => null,
    Image: ({ source }: { source: { uri: string } }) => createElement("img", { src: source.uri }),
    Pressable: ({ children, onPress, disabled, accessibilityLabel }: { children?: ReactNode; onPress?: () => void; disabled?: boolean; accessibilityLabel?: string }) =>
      createElement("button", { onClick: onPress, disabled, "aria-label": accessibilityLabel }, children),
    ScrollView: view, Text: view, View: view,
    Linking: { openURL: fixture.openURL },
    StyleSheet: { create: (styles: unknown) => styles, hairlineWidth: 1 },
  };
});
vi.mock("expo-web-browser", () => ({ openBrowserAsync: fixture.browse }));
vi.mock("@/build-hosts", () => ({ BUILD_HOSTS: {} }));
vi.mock("@/images", () => ({
  ImageViewer: ({ images, index }: { images: { name: string }[]; index: number | null }) => {
    fixture.viewer(index === null ? null : { index, names: images.map(({ name }) => name) });
    return null;
  },
}));
vi.mock("@/icon", () => ({ Icon: () => null }));
vi.mock("@/haptics", () => ({ haptic: vi.fn() }));
vi.mock("@/list", () => ({
  Busy: () => null,
  Row: ({ label, onPress, disabled }: { label: string; onPress: () => void; disabled: boolean }) =>
    createElement("button", { onClick: onPress, disabled }, label),
}));
vi.mock("@/press", () => ({ ripple: () => undefined, pressedFill: () => null }));
vi.mock("@/theme", () => ({ font: {}, mono: "mono", text: {}, useTheme: () => ({}) }));

const NOW = Date.UTC(2026, 10, 30, 12);
const PR = "https://github.com/acme/web/pull/412";
const FULL: SessionOutput = {
  summary: { text: "Added a dark mode switch to Settings. It remembers the choice.", at: NOW - 3 * 60_000 },
  preview: { url: "http://localhost:5173/settings", port: 5173, label: "localhost:5173/settings" },
  screenshots: [
    { id: "b", uri: "data:image/png;base64,b", caption: "Settings with dark mode on", at: 2 },
    { id: "a", uri: "data:image/png;base64,a", caption: "Settings before", at: 1 },
  ],
  pr: { url: PR, repo: "acme/web", number: 412, title: "Add a dark mode switch", state: "open", checks: { state: "failing", failed: 2 } },
  changedFiles: 3,
  tooLarge: { screenshots: 0, events: 0 },
};
const EMPTY: SessionOutput = { summary: null, preview: null, screenshots: [], pr: null, changedFiles: 0, tooLarge: { screenshots: 0, events: 0 } };

describe("the Summary", () => {
  let host: HTMLDivElement;
  let root: Root;
  beforeEach(() => {
    vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
    vi.clearAllMocks();
    fixture.openURL.mockResolvedValue(undefined);
    fixture.browse.mockResolvedValue({ type: "dismiss" });
    host = document.createElement("div");
    document.body.append(host);
    root = createRoot(host);
  });
  afterEach(async () => {
    await act(async () => root.unmount());
    host.remove();
    vi.unstubAllGlobals();
  });
  const render = (props: Partial<Parameters<typeof SessionOutputSummary>[0]>) =>
    act(async () => root.render(createElement(SessionOutputSummary, { output: FULL, atRest: true, now: NOW, ...props })));
  const button = (label: string) => {
    const found = [...host.querySelectorAll("button")].find((b) => b.textContent === label || b.getAttribute("aria-label") === label);
    expect(found, label).toBeDefined();
    return found!;
  };
  const press = (label: string) => act(async () => button(label).click());
  const desktop = (state: CloudMachine["state"], url: string) => {
    const machine: CloudMachine = {
      id: "cm_1", sessionId: "t_1", title: null, name: "Cloud", provider: "boat", size: "default", state, error: null,
      createdAt: "2026-11-30T00:00:00Z", sleepingSince: null, stopReason: null, queuedUntil: null, hostOnline: state === "ready",
    };
    return createElement(CloudDesktopRow, {
      machine,
      core: {
        cloudMachine: async () => machine,
        wakeCloudMachine: vi.fn(),
        cloudMachineLink: async () => ({ url, expiresAt: null }),
      },
      onWatch: vi.fn(),
    });
  };

  it("shows what changed, the preview, the screenshots and the pull request, in that order, and no diff", async () => {
    await render({});
    const words = host.textContent!;
    expect(words).toContain("Added a dark mode switch to Settings. It remembers the choice.");
    expect(words).toContain("Updated 3 minutes ago");
    expect(words).toContain("localhost:5173/settings");
    expect(words).toContain("Add a dark mode switch");
    expect(words).toContain("#412 · acme/web");
    expect(words).toContain("Open · 2 checks failing");
    const order = ["What changed", "See it", "Pull request", "Review the code on the desktop or the web"].map((part) => words.indexOf(part));
    expect(order).toEqual([...order].sort((a, b) => a - b));
    expect(order.every((at) => at >= 0)).toBe(true);
    expect([...host.querySelectorAll("img")].map((img) => img.getAttribute("src"))).toContain("data:image/png;base64,b");
    expect(words).not.toMatch(/diff|\+\d+ −\d+/i);
  });

  it("draws nothing while the agent works, or when the session produced nothing", async () => {
    await render({ atRest: false });
    expect(host.textContent).toBe("");
    await render({ output: EMPTY });
    expect(host.textContent).toBe("");
  });

  it("shows files when they are the only Summary output", async () => {
    await render({ output: EMPTY, files: createElement("div", null, "Files: report.pdf") });
    expect(host.textContent).toBe("Files: report.pdf");
  });

  it("opens a screenshot full screen, with the others to swipe to", async () => {
    await render({});
    await press("Open screenshot: Settings before");
    expect(fixture.viewer).toHaveBeenLastCalledWith({ index: 1, names: ["Settings with dark mode on", "Settings before"] });
  });

  it("opens the preview through its link in the in-app browser", async () => {
    const openPreview = vi.fn(async () => "https://p-5173.cm1.nexus.run/settings");
    await render({ openPreview });
    await press("Open preview");
    expect(openPreview).toHaveBeenCalledWith(FULL.preview);
    expect(fixture.browse).toHaveBeenCalledWith("https://p-5173.cm1.nexus.run/settings");
  });

  it("opens the signed desktop link in the in-app browser while the agent works", async () => {
    const url = "https://stream.nexus.inc/desktop?token=x%2Fy#view";
    await render({ atRest: false, desktop: desktop("ready", url) });
    expect(host.textContent).not.toContain("Open preview");
    await press("Watch desktop");
    expect(fixture.browse).toHaveBeenCalledWith(url);
    expect(fixture.openURL).not.toHaveBeenCalled();
  });

  it("shows Wake and watch desktop when a sleeping machine has no preview", async () => {
    await render({ output: EMPTY, desktop: desktop("sleeping", "") });
    button("Wake and watch desktop");
  });

  it("keeps purchase pages out of the desktop browser", async () => {
    await render({ output: EMPTY, desktop: desktop("ready", "https://nexus.inc/pricing") });
    await press("Watch desktop");
    expect(fixture.browse).not.toHaveBeenCalled();
    expect(fixture.openURL).not.toHaveBeenCalled();
    expect(host.textContent).toContain("The desktop didn't open.");
  });

  it("never opens a preview link to a page that buys something (App Review 5.6)", async () => {
    await render({ openPreview: async () => "https://nexus.inc/pricing" });
    await press("Open preview");
    expect(fixture.browse).not.toHaveBeenCalled();
    expect(fixture.openURL).not.toHaveBeenCalled();
    expect(host.textContent).toContain("The preview didn't open. Try again.");
  });

  it("says why the preview did not open", async () => {
    await render({ openPreview: async () => Promise.reject(new CoreError(403, "Port links are not on the cloud trial.", "cloud_trial_no_links")) });
    await press("Open preview");
    expect(fixture.browse).not.toHaveBeenCalled();
    expect(host.textContent).toContain("The cloud trial can't open previews.");
    await render({ openPreview: async () => Promise.reject(new CloudLinkProblem("This session's machine is gone.")) });
    await press("Open preview");
    expect(host.textContent).toContain("This session's machine is gone.");
  });

  it("without a link, says the preview runs on the computer", async () => {
    await render({});
    expect(host.textContent).toContain("It runs on the computer. Open it there.");
    expect([...host.querySelectorAll("button")].some((b) => b.textContent === "Open preview")).toBe(false);
  });

  it("opens the pull request on GitHub, and Ask to fix fills the composer", async () => {
    const onAsk = vi.fn();
    await render({ onAsk });
    await act(async () => button("Pull request 412: Add a dark mode switch, Open · 2 checks failing").click());
    expect(fixture.openURL).toHaveBeenCalledWith(PR);
    await press("Ask to fix");
    expect(onAsk).toHaveBeenCalledWith(ASK_TO_FIX);
  });

  it("offers Ask for a pull request when files changed without one", async () => {
    const onAsk = vi.fn();
    await render({ output: { ...EMPTY, changedFiles: 4 }, onAsk });
    expect(host.textContent).toContain("4 files changed · no pull request yet");
    await press("Ask for a pull request");
    expect(onAsk).toHaveBeenCalledWith(ASK_FOR_PULL);
  });

  it("opens Changes from the file count when a pull request already exists", async () => {
    const onChanges = vi.fn();
    await render({ onChanges });
    await press("3 files changed");
    expect(onChanges).toHaveBeenCalledTimes(1);
    expect(host.textContent).toContain("Add a dark mode switch");
  });

  it("says in one line what was too large to show, under See it when screenshots were", async () => {
    await render({ output: { ...FULL, tooLarge: { screenshots: 2, events: 0 } } });
    let words = host.textContent!;
    expect(words).toContain("2 screenshots were too large to show");
    expect(words.indexOf("See it")).toBeLessThan(words.indexOf("2 screenshots were too large to show"));
    expect(words.indexOf("2 screenshots were too large to show")).toBeLessThan(words.indexOf("Pull request"));

    await render({ output: { ...EMPTY, tooLarge: { screenshots: 1, events: 0 } } });
    expect(host.textContent).toContain("See it1 screenshot was too large to show");

    await render({ output: { ...FULL, tooLarge: { screenshots: 0, events: 3 } } });
    words = host.textContent!;
    expect(words.split("too large to show")).toHaveLength(2);
    expect(words.indexOf("Pull request")).toBeLessThan(words.indexOf("3 events were too large to show"));
  });

  it("shows only the parts that exist", async () => {
    await render({ output: { ...EMPTY, pr: { ...FULL.pr!, title: null, state: null, checks: null } } });
    const words = host.textContent!;
    expect(words).toContain("Pull request #412");
    expect(words).not.toContain("What changed");
    expect(words).not.toContain("See it");
    expect(words).not.toContain("Ask to fix");
  });
});
