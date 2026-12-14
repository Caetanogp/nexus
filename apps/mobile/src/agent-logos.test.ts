import { beforeEach, expect, it, vi } from "vitest";

const kept = vi.hoisted(() => new Map<string, unknown>());
vi.mock("@/store", () => ({
  load: (key: string) => kept.get(key),
  save: (key: string, value: unknown) => kept.set(key, value),
}));

beforeEach(() => {
  kept.clear();
  vi.resetModules();
});

it("shows agent logos until the person turns them off", async () => {
  const logos = await import("./agent-logos");
  expect(logos.agentLogosOn()).toBe(true);
  logos.setAgentLogos(false);
  expect(logos.agentLogosOn()).toBe(false);
  expect(kept.get(logos.AGENT_LOGOS_KEY)).toBe(false);
  logos.setAgentLogos(true);
  expect(logos.agentLogosOn()).toBe(true);
});

it("marks a row only when its agent is known and Agent logos is on", async () => {
  const { agentMark } = await import("./agent-logos");
  expect(agentMark("claude")).toBe("anthropic");
  expect(agentMark("codex")).toBe("openai");
  expect(agentMark(null)).toBeNull();
  expect(agentMark(undefined)).toBeNull();
  expect(agentMark("claude", false)).toBeNull();
});

it("keeps the choice across launches", async () => {
  kept.set("pref:agent-logos", false);
  expect((await import("./agent-logos")).agentLogosOn()).toBe(false);
});
