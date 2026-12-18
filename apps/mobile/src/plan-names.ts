import { legacyPlanNames, setPlanNames } from "@nexus/kit";

// The plan catalogue renames the previous price list's plans (`plus` → "Lite") once Gateway sells the new one. The
// phone reads it so a plan's name changes when Gateway's list changes, not with an app release. A catalogue that
// fails or is slow renames nothing new: the last names stay, and before any answer a plan keeps its own name.

/** Wait this long for the catalogue, then go on without it. */
export const CATALOG_TIMEOUT_MS = 5_000;
/** Read the catalogue again after this long. */
const FRESH_MS = 60 * 60_000;

type Catalog = { plansCatalog: (signal?: AbortSignal) => Promise<unknown> };

let last: { at: number; read: Promise<void> } | undefined;

/** Read the catalogue's names once an hour, before a plan is named. It never fails. */
export function readPlanNames(core: Catalog, now = Date.now()): Promise<void> {
  if (last && now - last.at < FRESH_MS) return last.read;
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), CATALOG_TIMEOUT_MS);
  const entry = {
    at: now,
    read: Promise.resolve()
      .then(() => core.plansCatalog(controller.signal))
      .then(
      // An answer that is not a catalogue keeps the last names, as a failure does.
      (answer) => {
        if (typeof (answer as { legacy_names?: unknown } | null)?.legacy_names === "object") setPlanNames(legacyPlanNames(answer));
      },
      // Not kept: the next screen asks again.
      () => {
        if (last === entry) last = undefined;
      },
    ),
  };
  entry.read.finally(() => clearTimeout(timer));
  last = entry;
  return entry.read;
}

/** Tests only: forget the last read. */
export function forgetPlanNames(): void {
  last = undefined;
  setPlanNames({});
}
