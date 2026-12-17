/**
 * Why a computer refused something, in the person's words: a code command's reason over the device link, the link's
 * control state, and Gateway's organization policy codes. No React Native, so vitest runs it.
 */
import { CoreError } from "@nexus/kit";

/** What a refused command says when the computer gave no reason the phone knows. */
export const REFUSED_FALLBACK = "The computer didn't run it. The session says why.";

/** What a session whose control is off says when the computer gave no reason the phone knows. */
export const CONTROL_OFF = "Turn on Remote control on the computer running this session.";

/** Gateway's codes for an organization policy that keeps sessions or session viewing off, and who changes it. */
const POLICY_TEXT = new Map([
  ["content_policy_never", "Your organization's session policy keeps sessions on each computer. An org admin can change it."],
  ["web_session_viewer_off", "Your organization turned off viewing sessions in a browser. An org admin can change it."],
]);

/** The computer's control state reasons on the device link (`control.reason`). */
const CONTROL_TEXT = new Map([
  ["control_off", CONTROL_OFF],
  ["not_allowed", "This computer doesn't take commands from this phone. Allow it in Settings › Devices on the computer."],
  ["policy", "Your organization's session policy doesn't allow Remote control. An org admin can change it."],
  ["ended", "This session ended on the computer. Start a new one to keep going."],
  ["not_ready", "This session isn't ready for commands yet. Try again in a moment."],
  ["unavailable", "The computer can't control this session right now."],
]);

/** A code command's own reasons for `rejected` on the device link. `refused` alone says nothing more. */
const COMMAND_TEXT = new Map([
  ["invalid_action", "The computer couldn't read this command. Update Nexus on the computer."],
  ["unknown_thread", "The computer doesn't have this session anymore."],
  ["duplicate", "The computer already refused this command once. The session says why."],
  ["unavailable", "The computer couldn't take the command just now. Try again."],
]);

/** Why a session's control is off, from the computer's reason on the link. */
export function controlOffText(reason?: string): string {
  return (reason && CONTROL_TEXT.get(reason)) || CONTROL_OFF;
}

/**
 * Why the computer refused a command. `reason`: the command's own code on the link, or, for a plain `refused`, the
 * session's control state reason while control is off. Unknown or none: the session says why.
 */
export function refusedText(reason?: string): string {
  return (reason && (COMMAND_TEXT.get(reason) ?? CONTROL_TEXT.get(reason))) || REFUSED_FALLBACK;
}

/** The organization policy an error names, in a sentence that says who can change it; none for any other error. */
export function policyText(error: unknown): string | undefined {
  return error instanceof CoreError && error.code ? POLICY_TEXT.get(error.code) : undefined;
}

/** Gateway's message for a route it does not have (its router's fallback). */
const NO_ROUTE = "no such endpoint";

export const GATEWAY_TOO_OLD = "Update Nexus Gateway to connect computers from this phone.";
export const COMPUTERS_UNREADABLE = "Couldn't read your computers. Try again.";

/**
 * A 404 on the computers list: Gateway lacks the route only when its router says so. Any other 404 is not a reason to
 * update Gateway. `undefined`: not a 404, so the caller says it as usual.
 */
export function computersNotFound(error: unknown): string | undefined {
  if (!(error instanceof CoreError) || error.status !== 404) return undefined;
  return gatewayLacksRoute(error) ? GATEWAY_TOO_OLD : COMPUTERS_UNREADABLE;
}

/** Gateway answered that it has no such route: an older Gateway. */
export function gatewayLacksRoute(error: unknown): boolean {
  return error instanceof CoreError && error.status === 404 && error.message === NO_ROUTE;
}
