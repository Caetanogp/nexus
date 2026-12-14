import { useSyncExternalStore } from "react";
import { hideAuthor, parseHidden, unhideAuthor, type HiddenAuthor } from "@/hidden-authors";
import { hiddenKey, migrateHidden } from "@/hidden-store";
import { Storage } from "@/store";

/**
 * The signed-in account's hidden authors (`hidden:authors:<user>`, `hidden-store.ts`), the same in every screen at
 * once. A sign-out keeps the list; the next account reads its own. `auth.tsx` names the account (`setHiddenOwner`).
 */
const listeners = new Set<() => void>();
let owner: string | undefined;
let read: { key: string; raw: string | null } | undefined;
let list: HiddenAuthor[] = [];

const notify = () => {
  for (const listener of listeners) listener();
};

/** The account whose list the screens show: its id, or undefined while it is not known. Moves the legacy list to it. */
export function setHiddenOwner(user: string | undefined) {
  const next = user || undefined;
  if (next === owner) return;
  owner = next;
  try {
    migrateHidden(Storage, owner);
  } catch {
    // No storage: nothing to move.
  }
  // Called while auth renders: the screens hear of it after, not during, that render.
  queueMicrotask(notify);
}

function current(): HiddenAuthor[] {
  const key = hiddenKey(owner);
  let raw: string | null;
  try {
    raw = Storage.getItemSync(key);
  } catch {
    return list;
  }
  if (read?.key !== key || read.raw !== raw) {
    read = { key, raw };
    list = parseHidden(raw);
  }
  return list;
}

function write(next: HiddenAuthor[]) {
  const key = hiddenKey(owner);
  const value = JSON.stringify(next);
  try {
    Storage.setItemSync(key, value);
  } catch {
    void Storage.setItemAsync(key, value).catch(() => undefined);
  }
  read = { key, raw: value };
  list = next;
  notify();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => void listeners.delete(listener);
}

/** The list as it is now, and a change to it: for work that ends after a screen has gone (`report-sheet.tsx`). */
export const hiddenAuthors = {
  current,
  change: (edit: (list: HiddenAuthor[]) => HiddenAuthor[]) => write(edit(current())),
};

export function useHiddenAuthors() {
  const hidden = useSyncExternalStore(subscribe, current);
  return {
    hidden,
    hide: (entry: HiddenAuthor) => write(hideAuthor(current(), entry)),
    unhide: (key: string) => write(unhideAuthor(current(), key)),
  };
}
