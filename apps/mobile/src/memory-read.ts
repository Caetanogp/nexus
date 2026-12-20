import { memoryProblem, type AgentClient, type AgentMemoryView } from "@nexus/kit";

/** How a read of the memory stands. `problem`: its title and its words. */
export type MemoryRead = { kind: "loading" } | { kind: "view"; view: AgentMemoryView } | { kind: "problem"; title: string; detail: string };

/**
 * One read of the person's Assistant memory (A16) through the agent API, as its page shows it. It keeps nothing on the
 * phone and never touches project memory.
 */
export async function readMemory(agent: AgentClient, signal?: AbortSignal): Promise<Exclude<MemoryRead, { kind: "loading" }>> {
  try {
    const call = await agent.memory(signal);
    return call.kind === "view" ? { kind: "view", view: call.view } : { kind: "problem", ...memoryProblem(call.failure.status, call.failure) };
  } catch {
    return { kind: "problem", ...memoryProblem(502) };
  }
}
