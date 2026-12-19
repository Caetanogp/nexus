import type { ComputerAgentChoices, ComputerRouteChoices } from "@nexus/kit/computer-types";
import { describe, expect, it } from "vitest";
import { commandModels, FIXED_MODEL } from "./command-model";

const route = (payer: ComputerRouteChoices["payer"], ids: string[]): ComputerRouteChoices => ({
  via: payer === "gateway" ? "nexus" : "subscription", payer, label: payer, detail: null, state: "usable", defaultModel: null,
  models: ids.map((id) => ({ id, name: id.toUpperCase(), efforts: [] })),
});
const agents: ComputerAgentChoices[] = [
  { agent: "claude", name: "Claude Code", routes: [route("plan", ["opus", "sonnet"]), route("gateway", ["sonnet", "haiku"])] },
  { agent: "codex", name: "Codex", routes: [route("plan", ["gpt-5.5"])] },
];

describe("commandModels", () => {
  it("offers the agent's models from every route once, in the computer's order", () => {
    expect(commandModels("claude", "opus", agents)).toEqual({ kind: "pick", models: [
      { id: "opus", name: "OPUS", efforts: [] }, { id: "sonnet", name: "SONNET", efforts: [] }, { id: "haiku", name: "HAIKU", efforts: [] },
    ] });
  });

  it("shows the running model first when the offers leave it out", () => {
    const picked = commandModels("codex", "gpt-old", agents);
    expect(picked.kind === "pick" && picked.models.map((m) => m.id)).toEqual(["gpt-old", "gpt-5.5"]);
  });

  it("keeps Antigravity's model, with the reason instead of a list", () => {
    expect(commandModels("antigravity", "gemini", agents)).toEqual({ kind: "fixed", reason: FIXED_MODEL });
  });
});
