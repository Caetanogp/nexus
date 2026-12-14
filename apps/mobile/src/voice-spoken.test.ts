import type { AgentMessage } from "@nexus/kit";
import { describe, expect, it } from "vitest";
import { REFUSED, spokenReply, UNANSWERED } from "./voice";
import { ASK_FAILED, DETAILS, spokenText } from "./voice-spoken";

// What voice mode says for a refusal or a failed ask: one short human line, never the raw error or a command.

/** The detail the agent API sent for an organization with no model key. */
const NO_KEY =
  "no Anthropic key for this organization: the Gateway API and coding agents run on the organization's own key, never on Nexus credit … an owner or admin adds one with `nexus keys add anthropic <key>`";

describe("a refusal in voice mode", () => {
  it("says one short line and never the raw error or the command, which shows on screen in the phone's words", () => {
    const reply = spokenReply([{ kind: "refused", rule: "r", detail: NO_KEY }]);
    expect(reply.extra).toBe(REFUSED);
    expect(`${reply.answer} ${reply.extra}`).not.toMatch(/`|nexus keys|Anthropic/);
    expect(reply.next).toBe("No Anthropic key for this organization. An owner or admin adds one under Settings → API keys.");
  });

  it("says the answer, then one line however many refusals came", () => {
    const answer: AgentMessage = { kind: "answer", text: "I tried.", model: "m", costUsd: 0 };
    const reply = spokenReply([answer, { kind: "refused", rule: "r", detail: NO_KEY }, { kind: "refused", rule: "r", detail: NO_KEY }]);
    expect(reply).toMatchObject({ answer: "I tried.", extra: REFUSED, needsYou: true });
    expect(reply.next).not.toContain("\n");
  });

  it("a failed ask, or a reply with nothing to say, is one short line too", () => {
    expect(UNANSWERED.problem).toBe(ASK_FAILED);
    expect(ASK_FAILED).toBe(`I couldn't get an answer. ${DETAILS}`);
    expect(spokenReply([])).toBe(UNANSWERED);
  });
});

describe("an answer's Markdown as words to say", () => {
  it("reads prose and lists as sentences, and says where code, formulas and tables are", () => {
    expect(spokenText("**Booked.** See [the place](https://x.example).\n\n- Ana said yes\n- Sam has not")).toBe("Booked. See the place. Ana said yes. Sam has not.");
    expect(spokenText("Run this:\n\n```sh\nls\n```")).toBe("Run this: The code is in the thread.");
    expect(spokenText("| a |\n| - |\n| 1 |")).toBe("The table is in the thread.");
    expect(spokenText("$$\nx^2\n$$")).toBe("The formula is in the thread.");
  });
});
