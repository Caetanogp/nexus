import { hideAuthor, parseHidden } from "./hidden-authors";

/**
 * Where the hidden list lives on the device (`use-hidden-authors.ts`). Each account has its own key,
 * `hidden:authors:<user id>`, which a sign-out keeps (`forgetAll`), so a hide lasts until the person unhides it, and
 * another person who signs in on the same phone starts with an empty list. `hidden:authors` is the list from before,
 * kept for no account: the first account that signs in after the update takes it, and it is removed. No React Native,
 * so vitest runs it.
 */
export const LEGACY_HIDDEN_KEY = "hidden:authors";
export const HIDDEN_PREFIX = "hidden:authors:";

/** The key of an account's list; the legacy key while the person's id is not known yet. */
export const hiddenKey = (user: string | undefined): string => (user ? HIDDEN_PREFIX + user : LEGACY_HIDDEN_KEY);

/** Whether `forgetAll` keeps `key` at sign-out: an account's hidden list. */
export const keptOnSignOut = (key: string): boolean => key.startsWith(HIDDEN_PREFIX);

export interface HiddenStorage {
  getItemSync(key: string): string | null;
  setItemSync(key: string, value: string): void;
  removeItemSync(key: string): void;
}

/**
 * Moves the legacy list into `user`'s, keeping the entries the account already has. Does nothing without a user or a
 * legacy list. Storage that refuses leaves the legacy list for the next try.
 */
export function migrateHidden(storage: HiddenStorage, user: string | undefined): void {
  if (!user) return;
  try {
    const legacy = storage.getItemSync(LEGACY_HIDDEN_KEY);
    if (legacy == null) return;
    const key = hiddenKey(user);
    const own = parseHidden(storage.getItemSync(key));
    const merged = parseHidden(legacy).reduce((list, entry) => (list.some((e) => e.key === entry.key) ? list : hideAuthor(list, entry)), own);
    storage.setItemSync(key, JSON.stringify(merged));
    storage.removeItemSync(LEGACY_HIDDEN_KEY);
  } catch {
    // Storage unavailable: the legacy list stays, and moves on the next start.
  }
}
