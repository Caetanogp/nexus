import { agentMaker } from "@/providers";
import { load, save } from "@/store";

/**
 * Preferences › Agent logos: each session row with a known agent shows its agent's mark, in Agents
 * (`agent-sessions.tsx`) and in the drawer (`drawer-sessions.tsx`), as the desktop app's sidebar does. On by default;
 * off keeps `false` on this phone.
 */
export const AGENT_LOGOS_KEY = "pref:agent-logos";

let enabled = load<unknown>(AGENT_LOGOS_KEY) !== false;

export const agentLogosOn = () => enabled;

export function setAgentLogos(value: boolean) {
  enabled = value;
  save(AGENT_LOGOS_KEY, value);
}

/** The maker whose mark a row with `agent` shows, or null: Agent logos off, or no agent known (a chat, a new thread). */
export const agentMark = (agent: string | null | undefined, on = enabled) => (on && agent ? agentMaker(agent) : null);
