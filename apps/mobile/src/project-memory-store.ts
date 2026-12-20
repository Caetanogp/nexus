import { emptyMemoryState, forgetNotes, type ProjectMemoryState } from "@nexus/kit";
import { Storage } from "./store";

/**
 * Project memory's copy on this phone (`project-memory-sync.ts` in the kit), one value per account and project:
 * `memory:<gateway>:<user>:<tenant>:<project>`. One value holds the notes, their revisions, the feed cursor, the
 * outbox and the drafts in review, so the applied revisions and the next cursor are written together, in one write.
 *
 * Sign-out removes every `memory:` key with the rest of the person's data (`forgetAll` in `store.ts`). An organization
 * switch keeps them: each key names its tenant, so another organization never reads it. Lost access and a removed
 * project forget the notes and hold the outbox (`forgetNotes`).
 */
const PREFIX = "memory:";

/** Whose copy: the signed-in Gateway, person and organization. */
export interface MemoryAccount {
  gateway: string;
  user: string;
  tenant: string;
}

const part = (text: string) => encodeURIComponent(text);
const accountPrefix = (account: MemoryAccount) => `${PREFIX}${part(account.gateway)}:${part(account.user)}:${part(account.tenant)}:`;

/** The key of one project's copy; undefined until the person and the organization are known. */
export function memoryKey(account: MemoryAccount, projectId: string): string | undefined {
  if (!account.gateway || !account.user || !account.tenant || !projectId) return undefined;
  return `${accountPrefix(account)}${part(projectId)}`;
}

/** The stored copy, or a fresh one when there is none or it does not read as this version's. */
export function loadMemory(key: string): ProjectMemoryState {
  try {
    const raw = Storage.getItemSync(key);
    const state = raw ? (JSON.parse(raw) as ProjectMemoryState) : undefined;
    return state?.v === 1 && Array.isArray(state.outbox) && state.notes && state.gone ? state : emptyMemoryState();
  } catch {
    return emptyMemoryState();
  }
}

/**
 * Keeps the copy before it returns. It throws when storage refuses, so the caller sends nothing it could not keep: an
 * op is stored as tried before it goes out, and a page's notes with its cursor before the next page is read.
 */
export function saveMemory(key: string, state: ProjectMemoryState): void {
  if (!state.outbox.length && !state.conflicts.length && !state.cursor && !Object.keys(state.notes).length) Storage.removeItemSync(key);
  else Storage.setItemSync(key, JSON.stringify(state));
}

/** Forgets one project's notes and cursor, and holds its outbox (lost access, a removed project). */
export function forgetProjectNotes(key: string): void {
  saveMemory(key, forgetNotes(loadMemory(key)));
}

/**
 * After the organization's project list was read: the account's copies of projects no longer in it forget their notes.
 */
export function forgetMissingProjects(account: MemoryAccount, projectIds: readonly string[], before?: (key: string) => void): void {
  const prefix = accountPrefix(account);
  const live = new Set(projectIds.map((id) => `${prefix}${part(id)}`));
  try {
    for (const key of Storage.getAllKeysSync()) {
      if (!key.startsWith(prefix) || live.has(key)) continue;
      // Work still running on that copy is fenced first, so it never stores what it read.
      before?.(key);
      forgetProjectNotes(key);
    }
  } catch {
    // The next list read tries again; a project's own route answers project_not_found meanwhile.
  }
}

/** A project the person can open, as the last good list showed it. */
export interface ProjectEntry {
  id: string;
  name: string;
}

/**
 * The live projects of a `GET /v1/projects` answer, or undefined when the answer does not read as a whole list: only
 * a whole list may forget the copies of projects missing from it.
 */
export function parseProjects(answer: unknown): ProjectEntry[] | undefined {
  const data = (answer as { data?: unknown } | null)?.data;
  if (!Array.isArray(data)) return undefined;
  const projects: ProjectEntry[] = [];
  for (const item of data as unknown[]) {
    const entry = item as { id?: unknown; name?: unknown; archivedAt?: unknown } | null;
    if (!entry || typeof entry.id !== "string" || !entry.id || typeof entry.name !== "string") return undefined;
    if (!entry.archivedAt) projects.push({ id: entry.id, name: entry.name });
  }
  return projects;
}

const listKey = (account: MemoryAccount) => `memory-projects:${part(account.gateway)}:${part(account.user)}:${part(account.tenant)}`;

/** The account's last good project list, for a launch without a network. Sign-out removes it with the rest. */
export function loadProjects(account: MemoryAccount): ProjectEntry[] | undefined {
  try {
    const raw = Storage.getItemSync(listKey(account));
    return raw ? parseProjects({ data: JSON.parse(raw) }) : undefined;
  } catch {
    return undefined;
  }
}

const offKey = (account: MemoryAccount) => `memory-off:${part(account.gateway)}:${part(account.user)}:${part(account.tenant)}`;

/** Whether this account's Gateway last said its memory routes are not there (404 or 405). Sign-out removes it. */
export function loadMemoryOff(account: MemoryAccount): boolean {
  try {
    return Storage.getItemSync(offKey(account)) === "1";
  } catch {
    return false;
  }
}

export function saveMemoryOff(account: MemoryAccount, off: boolean): void {
  try {
    if (off) Storage.setItemSync(offKey(account), "1");
    else Storage.removeItemSync(offKey(account));
  } catch {
    // The next answer records it again.
  }
}

export function saveProjects(account: MemoryAccount, projects: readonly ProjectEntry[]): void {
  try {
    Storage.setItemSync(listKey(account), JSON.stringify(projects));
  } catch {
    // The next list read keeps it again.
  }
}
