// @vitest-environment happy-dom
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { RowLead } from "./drawer-row-lead";

const logos = vi.hoisted(() => ({ on: true }));
vi.mock("@/agent-logos", () => ({ agentMark: (agent: string | null) => (logos.on && agent ? `maker:${agent}` : null) }));
vi.mock("@/provider-mark", () => ({ ProviderMark: ({ model, size }: { model: string; size: number }) => createElement("i", { "data-mark": model, "data-size": size }) }));
vi.mock("@/nav-row", () => ({ NavIcon: ({ name }: { name: string }) => createElement("i", { "data-icon": name }) }));

let host: HTMLDivElement;
let root: Root;
const draw = (props: { agent: string | null; chat?: boolean }) => act(async () => root.render(createElement(RowLead, props)));

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  logos.on = true;
  host = document.createElement("div");
  root = createRoot(host);
});
afterEach(async () => {
  await act(async () => root.unmount());
  vi.unstubAllGlobals();
});

it("draws a session's agent mark at the Agents row's size", async () => {
  await draw({ agent: "codex" });
  expect(host.querySelector("[data-mark]")?.getAttribute("data-mark")).toBe("maker:codex");
  expect(host.querySelector("[data-mark]")?.getAttribute("data-size")).toBe("14");
});

it("falls back to the agents icon with Agent logos off or no agent known", async () => {
  logos.on = false;
  await draw({ agent: "claude" });
  expect(host.querySelector("[data-mark]")).toBeNull();
  expect(host.querySelector("[data-icon]")?.getAttribute("data-icon")).toBe("agents");
  logos.on = true;
  await draw({ agent: null });
  expect(host.querySelector("[data-icon]")?.getAttribute("data-icon")).toBe("agents");
});

it("keeps a chat's icon: a chat has no agent", async () => {
  await draw({ agent: null, chat: true });
  expect(host.querySelector("[data-mark]")).toBeNull();
  expect(host.querySelector("[data-icon]")?.getAttribute("data-icon")).toBe("comment");
});
