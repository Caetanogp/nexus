/**
 * What the phone says about each computer Gateway lists: a verified one's state, or why it cannot be used. No React
 * Native, so vitest runs it.
 */
import type { ComputerPresence, ComputerProblem } from "@nexus/kit/computer-sessions";
import { DEVICE_APPROVAL_REQUIRED_MESSAGE } from "@nexus/kit/session-server-protocol";
import type { LinkProblem, LinkState } from "./computer-links";

/**
 * A computer Gateway lists that this phone cannot use, and why. `name` is unverified: shown, never trusted.
 * `expiresAt`: when its listed presence lapses, which only decides whether Remove from list shows.
 */
export type ComputerIssue = { computerId: string; runnerDeviceId?: string; name: string; expiresAt?: number; problem: ComputerProblem };

/** The issue for a presence that did not verify: its id, name and expiry as listed, when they read as such. */
export function computerIssue(presence: unknown, problem: ComputerProblem): ComputerIssue {
  const fields = presence && typeof presence === "object" ? presence as Record<string, unknown> : {};
  const text = (value: unknown, max: number) => typeof value === "string" && value.trim() ? value.trim().slice(0, max) : undefined;
  const expiresAt = typeof fields.expiresAt === "number" && Number.isSafeInteger(fields.expiresAt) ? fields.expiresAt : undefined;
  return {
    computerId: text(fields.computerId, 64) ?? "",
    ...(text(fields.runnerDeviceId, 128) ? { runnerDeviceId: text(fields.runnerDeviceId, 128) } : {}),
    name: text(fields.name, 80) ?? "A computer",
    ...(expiresAt !== undefined ? { expiresAt } : {}),
    problem,
  };
}

/** A verified computer's state: Online, Offline, or Remote control off. */
export function computerState(computer: Pick<ComputerPresence, "enabled">, awake: boolean): "online" | "offline" | "off" {
  return !computer.enabled ? "off" : awake ? "online" : "offline";
}

export const STATE_WORDS = { online: "Online", offline: "Offline", off: "Remote control off" } as const;

/** The line under a verified computer: what to do with it now. */
export const STATE_DETAIL = {
  online: "Open a new coding session in a saved project.",
  offline: "Wake it and keep Nexus open to use it from here.",
  off: "Remote control is off on this computer.",
} as const;

/** A computer's name as a chip shows it: without the `.local` a Mac's host name carries. */
export function shortComputerName(name: string): string {
  return name.trim().replace(/\.local$/i, "") || name;
}

/** A computer's device link in a few words, for a list row or a header (`computer-links.ts` `LinkState`). */
export function linkStateWords(state: LinkState): string {
  switch (state.kind) {
    case "direct": return "Online · same network";
    case "relay": return "Online";
    case "connecting": return "Connecting…";
    case "asleep": return "Asleep";
    case "offline": return "Offline";
    case "error": return LINK_PROBLEM_WORDS[state.reason];
  }
}

const LINK_PROBLEM_WORDS: Record<LinkProblem, string> = {
  revoked: "Removed this phone",
  remote_control_off: "Remote control off",
  policy: "Not allowed",
  computer_signed_out: "Signed out",
  taken_over: "Taken over",
  access_ended: "No access",
  phone_signed_out: "Sign in again",
  forbidden: "No access",
  not_found: "Not in your account",
  auth: "Connect again",
  approval_required: "Needs approval",
  not_allowed: "Allow on the computer",
};

/** The sentence for a computer this phone can't use right now, naming what happens next or what fixes it. */
export function linkStateText(state: LinkState, name: string): string {
  switch (state.kind) {
    case "direct": case "relay": return `Connected to ${name}.`;
    case "connecting": return `Connecting to ${name}…`;
    case "asleep": return "Asleep — Nexus will reconnect when it wakes.";
    case "offline": return `${name} is offline. Open Nexus on it to use it from here.`;
    case "error": switch (state.reason) {
      case "revoked": return "This phone was removed from the computer. Connect them again to use it from here.";
      case "remote_control_off": return `Turn on Remote control on ${name}.`;
      case "policy": return "Your organization doesn't allow controlling this computer from a phone. An org admin can change it.";
      case "computer_signed_out": return `Nexus on ${name} is signed out. Sign in on it to use it from here.`;
      case "taken_over": return "Another Nexus took over this computer. Reconnecting…";
      case "access_ended": return "This phone no longer has access to this computer.";
      case "phone_signed_out": return "Sign in again to reach this computer.";
      case "forbidden": return "This phone isn't allowed to reach this computer.";
      case "not_found": return "This computer is no longer in your account.";
      case "auth": return "This computer didn't recognize this phone. Connect them again.";
      case "approval_required": return DEVICE_APPROVAL_REQUIRED_MESSAGE;
      case "not_allowed": return `Allow this phone on ${name}: it asks you there now.`;
    }
  }
}

/**
 * What this phone knows about trust when a computer does not verify. `approval`: the computer's device waits for this
 * phone's approval. `gatewayWaits`: Gateway offers to trust the person's devices, and this phone has not opted in.
 */
export type TrustContext = { approval?: boolean; gatewayWaits?: boolean };

/** What fixes a computer that cannot be used: the step a row's tap takes, or none. */
export type IssueFix = "switch" | "confirm" | "approve" | "trust" | "connect" | undefined;

/** The next step for an issue, given what this phone knows about trust. */
export function issueFix(problem: ComputerProblem, context: TrustContext = {}): IssueFix {
  switch (problem.reason) {
    case "organization": return "switch";
    case "unconfirmed": return "confirm";
    case "untrusted": return context.approval ? "approve" : context.gatewayWaits ? "trust" : "connect";
    case "invalid": return undefined;
  }
}

/** Why a computer cannot be used, in a sentence that names the fix. `organization`: its name, when known. */
export function issueText(problem: ComputerProblem, organization?: string, context: TrustContext = {}): string {
  switch (issueFix(problem, context)) {
    case "switch": return `This computer is signed in to ${organization ?? "another organization"}. Switch to it to use this computer.`;
    case "confirm": return "This phone doesn't trust this computer yet. Confirm the device that approved this phone.";
    case "approve": return "This computer waits for this phone's approval. Approve it in Computers, under Waiting for approval.";
    case "trust": return "This phone still uses approvals. Approve this computer on a trusted device, or choose Trust Gateway's list in Computers.";
    case "connect": return "This phone doesn't trust this computer yet. Connect them again.";
    case undefined: return "Couldn't verify this computer. Update Nexus on it, or connect them again.";
  }
}

/** The trust context of one listed computer: whether its device is among those waiting for this phone's approval. */
export function trustContext(issue: Pick<ComputerIssue, "runnerDeviceId">, pending: readonly { id: string }[], gatewayWaits: boolean): TrustContext {
  return { approval: !!issue.runnerDeviceId && pending.some((device) => device.id === issue.runnerDeviceId), gatewayWaits };
}

/** The two ways to take a computer off Computers. Remove from list keeps its device; the other revokes it. */
export const REMOVE_FROM_LIST = "Remove from list";
export const REMOVE_AND_REVOKE = "Remove and revoke…";

/**
 * Which removals a computer's menu offers. Remove from list: an offline computer, while this Gateway has the route.
 * Remove and revoke: a verified computer only, whose device this phone knows.
 */
export function removals({ offline, listRemoval, verified }: { offline: boolean; listRemoval: boolean; verified: boolean }): ("list" | "revoke")[] {
  return [...(offline && listRemoval ? ["list" as const] : []), ...(verified ? ["revoke" as const] : [])];
}

/** What Remove from list does, said before it does it: only the list changes. */
export function removeFromListText(name: string): string {
  return `${name} leaves this list. Its device stays trusted and keeps syncing. If Nexus runs on it again, it shows up here again. To keep it off for good, use Remove and revoke.`;
}

/** Why Remove from list did not run on an online computer, and what to do instead. */
export function onlineText(name: string): string {
  return `${name} is online. Quit Nexus on it first, or use Remove and revoke.`;
}

/** An older Gateway has no Remove from list: the option goes, and revoking still works. */
export const LIST_REMOVAL_UNSUPPORTED = "This Nexus Gateway can't remove a computer from the list yet. Use Remove and revoke, or update Gateway.";

/** What Remove and revoke does to a computer, said before it does it. */
export function removeText(name: string, approvedThisPhone = false): string {
  // The device that approved this phone: removing it can take trust from the devices it approved after.
  if (approvedThisPhone) return `${name} approved this phone. Removing it revokes its device: it stops syncing to this account until you set it up again, and this phone can stop trusting devices ${name} approved later, so other computers may stop showing here until you set them up again too.`;
  return `This revokes ${name}'s device. It stops syncing to this account, and this phone can't use it, until you set it up again on that computer.`;
}

/** The same, in a few words: Run on's row. */
export function issueWords(problem: ComputerProblem): string {
  switch (problem.reason) {
    case "organization": return "Other organization";
    case "unconfirmed":
    case "untrusted": return "Not trusted yet";
    case "invalid": return "Couldn't verify";
  }
}
