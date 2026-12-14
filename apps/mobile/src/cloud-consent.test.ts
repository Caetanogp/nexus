import { describe, expect, it } from "vitest";
import { withdrawable, type Agreed } from "./ai-consent";
import { agreeToCloudSend, cloudProviders } from "./cloud-consent";
import { AUTO } from "./meta";

const MODELS = [
  { id: AUTO, owned_by: "nexus" },
  { id: "anthropic/claude-opus-5.5", owned_by: "anthropic", provider: "anthropic" },
  { id: "deepseek/deepseek-v4.1-flash-1017", owned_by: "deepseek", provider: "baseten" },
  { id: "openai/gpt-6-sol", owned_by: "openai" },
];

/** The kept consent as the device keeps it, and each question the screen would show. */
function device(kept?: string[]) {
  const store: Agreed & { kept?: string[] } = { kept, load: () => store.kept, save: (p) => (store.kept = p) };
  const asked: string[][] = [];
  const answer = (allow: boolean) => async (providers: string[]) => (asked.push(providers), allow);
  return { store, answer, asked };
}

/** What the screens do: send only after an Allow. */
async function cloudSend(model: string | null | undefined, kept: Agreed, ask: (providers: string[]) => Promise<boolean>) {
  const sent: string[] = [];
  if (await agreeToCloudSend(model, MODELS, kept, ask)) sent.push("Fix the login bug");
  return sent;
}

describe("cloud-consent", () => {
  it("names the host of the chosen model, not its maker", () => {
    expect(cloudProviders("deepseek/deepseek-v4.1-flash-1017", MODELS)).toEqual(["baseten"]);
    expect(cloudProviders("anthropic/claude-opus-5.5", MODELS)).toEqual(["anthropic"]);
    // A model the list lacks (a cloud-only model): its provider from its id.
    expect(cloudProviders("google/gemini-3.8-pro", MODELS)).toEqual(["google"]);
  });

  it("names every provider the person may reach when the session's model is not known", () => {
    const all = ["anthropic", "baseten", "openai"];
    expect(cloudProviders(null, MODELS)).toEqual(all);
    expect(cloudProviders(undefined, MODELS)).toEqual(all);
    expect(cloudProviders(AUTO, MODELS)).toEqual(all);
  });

  it("blocks a cloud send when the person declines, and keeps nothing", async () => {
    const { store, answer, asked } = device();
    expect(await cloudSend("deepseek/deepseek-v4.1-flash-1017", store, answer(false))).toEqual([]);
    expect(asked).toEqual([["baseten"]]);
    expect(store.kept).toBeUndefined();
    // The next send asks again.
    expect(await cloudSend("deepseek/deepseek-v4.1-flash-1017", store, answer(true))).toEqual(["Fix the login bug"]);
    expect(asked).toHaveLength(2);
    expect(store.kept).toEqual(["baseten"]);
  });

  it("does not ask again for a provider already agreed to, in a chat or a cloud session", async () => {
    const { store, answer, asked } = device(["anthropic", "baseten"]);
    expect(await cloudSend("anthropic/claude-opus-5.5", store, answer(false))).toEqual(["Fix the login bug"]);
    expect(await cloudSend("deepseek/deepseek-v4.1-flash-1017", store, answer(false))).toEqual(["Fix the login bug"]);
    expect(asked).toEqual([]);
    // A new provider asks, and an Allow adds it to the kept list.
    expect(await cloudSend("openai/gpt-6-sol", store, answer(true))).toEqual(["Fix the login bug"]);
    expect(asked).toEqual([["openai"]]);
    expect(store.kept).toEqual(["anthropic", "baseten", "openai"]);
  });

  it("asks again after the person withdraws consent in Privacy settings", async () => {
    const { store, answer, asked } = device(["anthropic"]);
    const kept = withdrawable({ ...store, remove: () => (store.kept = undefined) });
    expect(await cloudSend("anthropic/claude-opus-5.5", kept, answer(false))).toEqual(["Fix the login bug"]);
    expect(kept.withdraw()).toBe(true);
    expect(await cloudSend("anthropic/claude-opus-5.5", kept, answer(false))).toEqual([]);
    expect(asked).toEqual([["anthropic"]]);
  });
});
