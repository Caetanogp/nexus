import type { CurrentTenantResponse } from "@nexus/kit";
import { accountOf } from "./app-sign-in";

/**
 * Debug builds only: sign in to a local test Gateway with an API key, for automated tests (`dev/key-sign-in`). Only
 * that route imports this file, and a production bundle leaves the route out (`scripts/route-blocklist.js`), so a
 * release build has neither. `scripts/release-bundle-check.mjs` proves it on the built bundle.
 */

/** A Gateway on this machine. An Android emulator reaches its host's port through `adb reverse`. */
const LOOPBACK = new Set(["localhost", "127.0.0.1", "[::1]"]);
/** RFC 6750's token characters, so a key never carries a space, a newline or a quote into a header. */
const KEY = /^[A-Za-z0-9._~+/=-]{8,512}$/;

type Me = Pick<CurrentTenantResponse, "tenant" | "user">;

/** The Gateway's base URL and the key, or an Error that says what is wrong. */
export function readKeySignIn(params: { gateway?: string; key?: string }): { gateway: string; key: string } {
  const gateway = params.gateway?.trim();
  const key = params.key?.trim();
  if (!gateway) throw new Error("Missing the test Gateway's URL (gateway=).");
  if (!key) throw new Error("Missing the API key (key=).");
  if (!KEY.test(key)) throw new Error("The API key is malformed.");
  let url: URL;
  try {
    url = new URL(gateway);
  } catch {
    throw new Error("The test Gateway's URL is malformed.");
  }
  if (url.protocol !== "http:" && url.protocol !== "https:") throw new Error("The test Gateway's URL must be http or https.");
  if (url.username || url.password || url.search || url.hash) throw new Error("The test Gateway's URL must have no credentials, query or fragment.");
  if (!LOOPBACK.has(url.hostname)) throw new Error("Only a test Gateway on this machine (localhost, 127.0.0.1 or [::1]) is allowed.");
  return { gateway: `${url.origin}${url.pathname}`.replace(/\/+$/, ""), key };
}

/** Checks the key with the Gateway (`me`), and returns the sign-in to keep. */
export async function keySignIn(params: { gateway?: string; key?: string }, me: (gateway: string, key: string) => Promise<Me>) {
  const { gateway, key } = readKeySignIn(params);
  const answer = await me(gateway, key).catch(() => {
    throw new Error("The test Gateway refused this API key, or did not answer.");
  });
  return { gateway, token: key, ...accountOf(answer), user: answer.user?.id ?? "" };
}
