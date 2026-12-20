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
export function forgetMissingProjects(account: MemoryAccount, projectIds: readonly string[]): void {
  const prefix = accountPrefix(account);
  const live = new Set(projectIds.map((id) => `${prefix}${part(id)}`));
  try {
    for (const key of Storage.getAllKeysSync()) if (key.startsWith(prefix) && !live.has(key)) forgetProjectNotes(key);
  } catch {
    // The next list read tries again; a project's own route answers project_not_found meanwhile.
  }
}
