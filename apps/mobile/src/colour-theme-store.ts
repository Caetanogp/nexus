import { useSyncExternalStore } from "react";
import type { AccountTheme, ThemeChoice } from "@nexus/kit";
import { NEXUS, themeOf, type ColourTheme } from "./colour-theme";
import { load, save } from "./store";

/**
 * The colour theme this phone wears, and whether it follows the account's (`/v1/theme`).
 *
 * The choice is kept on the phone (`colour-theme`), so the first frame wears it before any request. At sign-out the
 * account's choice goes with the rest (`forgetAccountTheme`). The sync switch is the phone's own (`pref:colour-theme-sync`,
 * absent = on).
 * On: the account's copy is read after sign-in and when the app comes back, and a pick is saved to the account at the
 * version last read; a save from another device since (412) reads the account again and wears its copy. Off: the
 * phone never reads or writes the account, and its own choice is the whole story. Back on: the account's copy wins.
 */

/** The build switch: `EXPO_PUBLIC_NEXUS_COLOUR_THEMES=on`. Off, the phone wears Nexus's colours and shows no picker. */
export const colourThemesOn = (flag: string | undefined) => flag?.trim().toLowerCase() === "on";
export const COLOUR_THEMES = colourThemesOn(process.env.EXPO_PUBLIC_NEXUS_COLOUR_THEMES);

const CHOICE = "colour-theme";
const SYNC = "pref:colour-theme-sync";

/** The Gateway calls the sync needs, as the kit's core client has them. */
export interface ThemeClient {
  myTheme(): Promise<AccountTheme>;
  setMyTheme(choice: ThemeChoice): Promise<AccountTheme>;
}

export interface ColourThemeState {
  choice: ThemeChoice;
  /** The theme worn, or `undefined` for Nexus's look. */
  worn: ColourTheme | undefined;
  sync: boolean;
}

function readChoice(): ThemeChoice {
  const kept = load<Partial<ThemeChoice>>(CHOICE);
  const selected = typeof kept?.selected === "string" ? kept.selected : NEXUS;
  const imported = Array.isArray(kept?.imported) ? kept.imported.filter((entry) => typeof entry?.id === "string") : [];
  return { selected, imported };
}

const stateOf = (choice: ThemeChoice, sync: boolean): ColourThemeState => ({
  choice,
  worn: themeOf(choice.selected, choice.imported),
  sync,
});

let state = stateOf(readChoice(), load<boolean>(SYNC) !== false);
const listeners = new Set<() => void>();
/** Raised at sign-out: an answer to a read or a save sent before it must not wear that account's theme again. */
let session = 0;

const publish = (next: ColourThemeState) => {
  state = next;
  for (const listener of listeners) listener();
};

export const colourThemeState = (): ColourThemeState => state;

export function subscribeColourTheme(listener: () => void) {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export const useColourThemeState = () => useSyncExternalStore(subscribeColourTheme, colourThemeState);

/** Wear and keep `choice` on the phone. */
function keep(choice: ThemeChoice) {
  const kept = { selected: choice.selected, imported: choice.imported.map(({ id, theme }) => ({ id, theme })) };
  save(CHOICE, kept);
  publish(stateOf(kept, state.sync));
}

/**
 * Read the account's choice and wear it, when the phone syncs. An account that never chose (version 0) takes the
 * phone's own choice, if it has one, so a theme picked before the switch went on is not lost.
 */
export async function readAccount(core: ThemeClient): Promise<void> {
  if (!state.sync) return;
  const signedIn = session;
  const account = await core.myTheme();
  if (!state.sync || signedIn !== session) return;
  if (account.version === 0) {
    if (state.choice.selected === NEXUS) return;
    const saved = await core.setMyTheme(state.choice);
    if (signedIn === session) keep(saved);
    return;
  }
  keep(account);
}

/**
 * Sign-out: the account's theme goes with it, so the signed-out screens and the next person wear Nexus's look. An answer
 * still on its way for the old sign-in is dropped. The sync switch stays: it is this phone's own. With sync off, the
 * choice was made on this phone and never read from the account, so it stays too, as a device preference.
 */
export function forgetAccountTheme() {
  session++;
  picks++;
  if (!state.sync) {
    keep(state.choice);
    return;
  }
  save(CHOICE, { selected: NEXUS, imported: [] });
  publish(stateOf({ selected: NEXUS, imported: [] }, state.sync));
}

export type Picked = "kept" | "saved" | "stale" | "failed";

/** The newest pick's number: an answer for an older pick must not wear what it saved over a newer one. */
let picks = 0;
/** Saves run one after another, so each sends the version the one before it answered with. */
let saving: Promise<unknown> = Promise.resolve();

/**
 * Wear `id` at once and keep it on the phone; when the phone syncs, save it to the account. `stale`: another device
 * saved first, and the phone now wears the account's copy. `failed`: worn and kept here, not on the account.
 *
 * Picks in quick succession: each waits for the save before it, a pick that a newer one replaced while it waited is
 * not sent, and only the newest pick's answer is worn. So a slow answer never puts back an older choice, and no save
 * goes out with the version from before the previous one.
 */
export async function pickColourTheme(id: string, core: ThemeClient | null | undefined): Promise<Picked> {
  keep({ ...state.choice, selected: id });
  if (!state.sync || !core) return "kept";
  const pick = ++picks;
  const signedIn = session;
  const turn = saving.then(async (): Promise<Picked> => {
    if (pick !== picks || signedIn !== session) return "kept";
    try {
      const saved = await core.setMyTheme(state.choice);
      if (pick === picks && signedIn === session) keep(saved);
      return "saved";
    } catch (error) {
      if ((error as { status?: number } | null)?.status !== 412) return "failed";
      if (pick === picks && signedIn === session) await readAccount(core).catch(() => undefined);
      return "stale";
    }
  });
  saving = turn.catch(() => undefined);
  return turn;
}

/** Turn syncing on or off on this phone. On again, the account's copy is read and wins. */
export async function setColourThemeSync(on: boolean, core: ThemeClient | null | undefined): Promise<void> {
  save(SYNC, on);
  publish({ ...state, sync: on });
  if (on && core) await readAccount(core);
}
