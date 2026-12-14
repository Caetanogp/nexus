import type { CoreClient } from "@nexus/kit";
import { useCallback, useSyncExternalStore } from "react";
import { useStored } from "./auth";
import { nextCloudPins } from "./cloud-row-actions";

type Store = { keys: string[]; loaded: boolean; listeners: Set<() => void> };
const stores = new WeakMap<CoreClient, Store>();

/**
 * The cloud sessions pinned on this phone, newest pin first, as their row keys (`cloud:…`). Gateway's pins take only
 * Chat and synced sessions, so these stay on the device, for each organization. Every screen that shows pins shares one
 * list, so a pin in Recents shows in the drawer at once.
 */
export function useCloudPins(core: CoreClient) {
  const storage = useStored<string[]>("choice", "cloud-session-pins");
  let store = stores.get(core);
  if (!store) {
    store = { keys: [], loaded: false, listeners: new Set() };
    stores.set(core, store);
  }
  // The organization may be unknown on the first render: read the saved pins once it is.
  if (!store.loaded) {
    const saved = storage.load();
    if (saved) store.keys = saved;
    store.loaded = saved !== undefined;
  }
  const owner = store;
  const subscribe = useCallback((listener: () => void) => {
    owner.listeners.add(listener);
    return () => { owner.listeners.delete(listener); };
  }, [owner]);
  const getSnapshot = useCallback(() => owner.keys, [owner]);
  const keys = useSyncExternalStore(subscribe, getSnapshot, getSnapshot);
  const set = useCallback((key: string, pinned: boolean) => {
    owner.keys = nextCloudPins(owner.keys, key, pinned);
    owner.loaded = true;
    storage.save(owner.keys);
    for (const listener of owner.listeners) listener();
  }, [owner, storage]);
  return { keys, set };
}
