import type { CloudEndResult, CloudEndTarget } from "./cloud-end";
import type { CloudRow, CloudTree } from "./cloud-sessions";

/**
 * What a cloud session's row offers on a long press, in this order: Pin, Rename, Put to sleep, Archive, Archive with
 * subsessions, Delete. The UI is `cloud-row-menu.tsx`; these rules have no React Native, so vitest runs them.
 */
export type CloudRowActionKey = "pin" | "rename" | "sleep" | "archive" | "archive-all" | "delete";

type Row = Pick<CloudRow, "key" | "sessionId" | "machineId" | "machineState" | "threadId" | "asleep" | "rootId">;

/** The row's id in pins: its key without `cloud:`, so `sessionKey({ source: "cloud", id })` is the row's key again. */
export const cloudPinId = (row: Pick<CloudRow, "key">) => row.key.replace(/^cloud:/, "");

/** The machine is up: Put to sleep shows only then, as on the session's screen. */
export const canSleep = (row: Row) => !!row.machineId && row.machineState === "ready" && !row.asleep;

/**
 * Rename goes to the session's host (`CloudSteer.rename`), as the desktop's does: Gateway has no rename for a cloud
 * session. It needs the thread, and a machine that is up, so a rename never wakes a sleeping machine.
 */
export const canRename = (row: Row) => !!row.threadId && canSleep(row);

/**
 * What `cloudEnd` ends for the row: its machine. A row with no machine yet has none, as the session's screen has no menu
 * then. A state this device does not know yet (an older cached row) counts as a live machine, so the warning shows.
 */
export function cloudEndTarget(row: Row): CloudEndTarget | null {
  if (!row.machineId) return null;
  return { machineId: row.machineId, machineState: row.machineState ?? "ready", sessionId: row.sessionId };
}

/** The row's actions. `children` is how many of its subsessions the list shows under it. */
export function cloudRowActionKeys(row: Row, children = 0): CloudRowActionKey[] {
  const keys: CloudRowActionKey[] = ["pin"];
  if (canRename(row)) keys.push("rename");
  if (!cloudEndTarget(row)) return keys;
  if (canSleep(row)) keys.push("sleep");
  keys.push("archive");
  if (children > 0) keys.push("archive-all");
  keys.push("delete");
  return keys;
}

/** The cloud pins after a Pin or Unpin: the newest pin first, each key once. */
export function nextCloudPins(keys: readonly string[], key: string, pinned: boolean): string[] {
  const others = keys.filter((other) => other !== key);
  return pinned ? [key, ...others] : others;
}

/**
 * The pinned cloud rows, in the pins' order, each with the subsessions the list shows under it, and the rest of the
 * rows for the groups. A pinned subsession stands alone in Pinned.
 */
export function splitCloudPins<T extends Pick<CloudRow, "key" | "sessionId" | "rootId">>(rows: readonly T[], keys: readonly string[]): { pinned: CloudTree<T>[]; rest: T[] } {
  const pinnedKeys = new Set(keys);
  const byKey = new Map(rows.map((row) => [row.key, row]));
  const pinned = keys.flatMap((key) => {
    const row = byKey.get(key);
    if (!row) return [];
    const children = row.rootId || !row.sessionId ? [] : rows.filter((child) => child.rootId === row.sessionId && !pinnedKeys.has(child.key));
    return [{ row, children }];
  });
  const shown = new Set(pinned.flatMap(({ row, children }) => [row.key, ...children.map((child) => child.key)]));
  return { pinned, rest: rows.filter((row) => !shown.has(row.key)) };
}

/** What ending several rows came to: the ones ended, the ones that need the person to confirm first, and why. */
export type EndedRows<T> = { ended: T[]; held: T[]; worktrees: string[]; error?: unknown };

/**
 * Ends `rows` one after another through `cloudEnd`. Rows that need a confirmation (`unpushed`, `unchecked`) are held,
 * with their worktrees, for the warning sheet; the rest end. The first error stops the run, and the rows ended before it
 * stay ended.
 */
export async function endCloudRows<T extends Row>(
  end: (target: CloudEndTarget, options: { force: boolean }) => Promise<CloudEndResult>,
  rows: readonly T[],
  force: boolean,
): Promise<EndedRows<T>> {
  const result: EndedRows<T> = { ended: [], held: [], worktrees: [] };
  for (const row of rows) {
    const target = cloudEndTarget(row);
    if (!target) continue;
    try {
      const outcome = await end(target, { force });
      if (outcome.kind === "ended") result.ended.push(row);
      else {
        result.held.push(row);
        if (outcome.kind === "unpushed") result.worktrees.push(...outcome.worktrees);
      }
    } catch (error) {
      return { ...result, error };
    }
  }
  return result;
}
