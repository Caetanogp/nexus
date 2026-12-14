import { describe, expect, it } from "vitest";
import { PAYMENT_REFUSAL, refusalWords } from "./plan";

describe("an Assistant refusal's words", () => {
  it("replaces words that send the person to pay", () => {
    for (const detail of [
      "Your Nexus credits ran out: buy more in Billing (`nexus billing`).",
      "An owner raises the limit or buys credits in Billing.",
      "The card was declined. An owner adds another card in Billing.",
      "Pick a plan to keep going.",
      "The invoice for October is unpaid.",
    ]) {
      expect(refusalWords(detail), detail).toBe(PAYMENT_REFUSAL);
    }
  });

  it("keeps other refusals as the agent said them", () => {
    const policy = "Your organization's policy doesn't allow sending email to people outside it.";
    expect(refusalWords(policy)).toBe(policy);
  });

  it("names a missing provider key in the phone's words, though Gateway's words mention credit", () => {
    const detail =
      "no OpenAI key for this organization: the Gateway API and coding agents run on the organization's own key, never on Nexus credit, which pays only for Nexus features (chat, Review); an owner or admin adds one with `nexus keys add openai <key>`";
    expect(refusalWords(detail)).toBe("No OpenAI key for this organization. An owner or admin adds one under Settings → API keys.");
  });

  it("says no way to pay in its own words", () => {
    expect(PAYMENT_REFUSAL).not.toMatch(/\b(?:buy|add a card|pick a plan|pay it|upgrade)\b/i);
  });
});
