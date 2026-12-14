/**
 * The actions Siri, Shortcuts, Spotlight and the iOS controls run (`targets/controls/_shared/NexusIntents.swift`).
 * Ask Nexus with words or a link keeps them in the Share inbox, and the Share review opens them (`share-inbox.ts`).
 * Ask Nexus with nothing, and Analyze Photo, leave one request (`intent-request.json`) that the app takes once someone
 * is signed in. Open Nexus leaves nothing: the app opens where it was.
 *
 * The parts with no React Native in them, so the repository's vitest runs them. The request is untrusted input.
 */

/** What the app does: open a new chat, or open a new chat and then the camera. */
export type SystemAction = "ask" | "photo";

/** A request older than this is not done: it waited through a sign-in that took too long to still be wanted. */
export const REQUEST_MAX_AGE_MS = 60 * 60 * 1000;

const ACTIONS: readonly SystemAction[] = ["ask", "photo"];

/** The action of one `intent-request.json`, or null when it is not one, or too old. */
export function actionOf(raw: string | null, now: number): SystemAction | null {
  if (!raw) return null;
  let data: Record<string, unknown>;
  try {
    data = JSON.parse(raw);
  } catch {
    return null;
  }
  if (!data || typeof data !== "object" || data.version !== 1 || !ACTIONS.includes(data.action as SystemAction)) return null;
  const createdAt = typeof data.createdAt === "string" ? Date.parse(data.createdAt) : NaN;
  if (!Number.isFinite(createdAt) || now - createdAt > REQUEST_MAX_AGE_MS || createdAt - now > 60_000) return null;
  return data.action as SystemAction;
}
