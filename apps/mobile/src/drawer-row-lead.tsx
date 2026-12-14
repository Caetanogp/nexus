import { agentMark } from "@/agent-logos";
import { NavIcon } from "@/nav-row";
import { ProviderMark } from "@/provider-mark";

/**
 * A drawer session row's leading mark: its agent's logo when the agent is known and Agent logos is on (`agent-logos.ts`),
 * at the Agents row's size; otherwise what the row is, a chat or an agent session.
 */
export function RowLead({ agent, chat = false }: { agent: string | null; chat?: boolean }) {
  const mark = chat ? null : agentMark(agent);
  if (mark) return <ProviderMark model={mark} size={14} />;
  return <NavIcon name={chat ? "comment" : "agents"} />;
}
