import type { ComputerAgentChoices, ComputerModelChoice } from "@nexus/kit/computer-types";

/**
 * The models a phone may name for a session that its computer's settings do not describe, such as a run in a terminal.
 * The phone sends the choice as a `model` command, and the session's runner applies it.
 * - `pick`: the computer's offers for the session's agent, every payment route together. The session's current model
 *   comes first when the offers leave it out, so the list always shows what runs.
 * - `fixed`: the agent keeps its model for the whole run.
 */
export type CommandModels = { kind: "pick"; models: ComputerModelChoice[] } | { kind: "fixed"; reason: string };

export const FIXED_MODEL = "Antigravity keeps the model it started with. Change it on the computer.";

export function commandModels(agent: string | null, current: string | null, agents: readonly ComputerAgentChoices[]): CommandModels {
  if (agent === "antigravity") return { kind: "fixed", reason: FIXED_MODEL };
  const offered = new Map<string, ComputerModelChoice>();
  for (const route of agents.find((entry) => entry.agent === agent)?.routes ?? []) {
    for (const model of route.models) if (!offered.has(model.id)) offered.set(model.id, model);
  }
  const models = [...offered.values()];
  if (current && !offered.has(current)) models.unshift({ id: current, name: current, efforts: [] });
  return { kind: "pick", models };
}

/** What a model change also does, said on the model list. None when it does only what it says. */
export function modelChangeNote(agent: string | null): string | undefined {
  switch (agent) {
    case "claude": return "Also your default for new Claude Code sessions.";
    case "codex": return "Codex uses it from your next message.";
    default: return undefined;
  }
}
