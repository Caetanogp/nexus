/**
 * "Sign in again" for the same account, signed in already: a fresh token and sign-in time, nothing else. The device key,
 * this phone's device id, Remote control's consent and what the app kept all stay, so the phone does not register as
 * a new device. Another account is refused: that one signs out first.
 */
import type { Provider } from "./app-sign-in";

/** What the sign-in sheet's code exchange returns, as far as a renewed sign-in needs it. */
export interface Granted {
  access_token: string;
  expires_at?: string;
  ui_url?: string | null;
  tenant: { id: string; slug?: string | null };
  user?: { id: string } | null;
}

/** The kept sign-in's fields a renewal reads and writes (`Saved` in `auth.tsx`). */
export interface Renewable {
  gateway: string;
  token: string;
  user?: string;
  ui?: string;
  org?: string;
  expiresAt?: string;
  signedInAt?: string;
  provider?: Provider;
}

export const OTHER_ACCOUNT = "That is another account. Sign in with the account this phone uses, or sign out first.";

export interface RenewDeps<S extends Renewable> {
  saved: S;
  provider: Provider;
  /** The system sign-in sheet and the code exchange; `undefined` when the person closed the sheet. */
  authorize(provider: Provider): Promise<Granted | undefined>;
  /** Keeps the renewed sign-in, as a new sign-in is kept (`keepSignIn`). */
  keep(next: S, tenant: Granted["tenant"]): Promise<void>;
  /** Gives up a token: no 401 on it signs out, and Gateway revokes it. */
  retire(token: string): Promise<void>;
  uiOrigin(gateway: string, uiUrl?: string | null): string | undefined;
  now(): number;
}

/** Signs in again as the same person. Returns `false` when the person closed the sheet. */
export async function signInAgain<S extends Renewable>(deps: RenewDeps<S>): Promise<boolean> {
  const { saved } = deps;
  const granted = await deps.authorize(deps.provider);
  if (!granted) return false;
  const user = granted.user?.id;
  if (user && saved.user && user !== saved.user) {
    await deps.retire(granted.access_token);
    throw new Error(OTHER_ACCOUNT);
  }
  await deps.keep({
    ...saved,
    token: granted.access_token,
    ui: deps.uiOrigin(saved.gateway, granted.ui_url) ?? saved.ui,
    org: granted.tenant.slug || granted.tenant.id,
    user: user ?? saved.user,
    expiresAt: granted.expires_at,
    signedInAt: new Date(deps.now()).toISOString(),
    provider: deps.provider,
  }, granted.tenant);
  await deps.retire(saved.token);
  return true;
}
