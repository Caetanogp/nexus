import type { ProjectMemoryClient } from "@nexus/kit";
import { clearProjectScope, sessionTicket } from "./project-memory-scope";
import { forgetMissingProjects, loadMemoryOff, parseProjects, saveMemoryOff, saveProjects, type MemoryAccount, type ProjectEntry } from "./project-memory-store";
import type { SyncResult } from "./project-memory-sync-task";

/**
 * Records what a sync said of the Gateway's memory routes. `off` (a 404 or 405 from them) hides each project's Memory
 * entry on the list; any answer from the routes shows it again. `retry` says nothing either way. The copies and drafts
 * stay as they are.
 */
export function recordAvailability(account: MemoryAccount | undefined, result: SyncResult | "ended"): void {
  if (!account || result === "retry" || result === "ended") return;
  setMemoryOff(account, result === "off");
}

const availabilityWatchers = new Set<() => void>();

/**
 * Calls `listener` each time the recorded availability changes, so a list that stays mounted (behind an open Memory
 * page) offers or hides its entries at once. Returns the unsubscribe.
 */
export function watchAvailability(listener: () => void): () => void {
  availabilityWatchers.add(listener);
  return () => void availabilityWatchers.delete(listener);
}

function setMemoryOff(account: MemoryAccount, off: boolean): void {
  if (loadMemoryOff(account) === off) return;
  saveMemoryOff(account, off);
  for (const listener of [...availabilityWatchers]) listener();
}

/** Whether the list offers each project's Memory entry: not after the Gateway said its memory routes are not there. */
export const memoryOffered = (account: MemoryAccount | undefined): boolean => !account || !loadMemoryOff(account);

/**
 * While the entries are hidden, asks one project's memory state once per list read: when the routes answer anything but
 * a 404 or 405, the entries show again. Says whether they show now.
 */
export async function recheckAvailability(account: MemoryAccount | undefined, projects: readonly ProjectEntry[], api: ProjectMemoryClient): Promise<boolean> {
  if (memoryOffered(account) || !projects[0]) return memoryOffered(account);
  const ticket = sessionTicket();
  const answer = await api.state(projects[0].id);
  if (!ticket.live()) return false;
  if (answer.ok || (answer.scope !== "off" && answer.scope !== "retry")) setMemoryOff(account!, false);
  return memoryOffered(account);
}

/** What a read of the project list came to: the list, an answer that is not a whole list, or a scope that ended. */
export type ProjectsRead = { kind: "list"; projects: ProjectEntry[] } | { kind: "invalid" } | { kind: "ended" };

/**
 * Reads the organization's project list with `request` (`GET /v1/projects`). Its ticket is taken when the read starts:
 * an answer that lands after a sign-out or an organization switch keeps and shows nothing. Only a whole list is kept as
 * the account's last good list, and only it forgets the copies of projects missing from it. A failure of a read whose
 * scope still holds throws, for the view to say.
 */
export async function readProjects(request: () => Promise<unknown>, account: MemoryAccount | undefined): Promise<ProjectsRead> {
  const ticket = sessionTicket();
  let answer: unknown;
  try {
    answer = await request();
  } catch (error) {
    if (!ticket.live()) return { kind: "ended" };
    throw error;
  }
  if (!ticket.live()) return { kind: "ended" };
  const projects = parseProjects(answer);
  if (!projects) return { kind: "invalid" };
  if (account) {
    saveProjects(account, projects);
    forgetMissingProjects(
      account,
      projects.map((project) => project.id),
      clearProjectScope,
    );
  }
  return { kind: "list", projects };
}
