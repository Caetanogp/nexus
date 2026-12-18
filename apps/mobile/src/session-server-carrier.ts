/**
 * Gateway's session server as the device links' carrier (`computer-links.ts` `LinkCarrier`): the screens keep asking
 * the links for requests, commands and watches by computer, and the session server answers for every computer it
 * knows. Its words become the link's: `sessionId` is the session's `threadId`, and a command's states end in
 * `completed` or `rejected` (an expired one is rejected with the reason `expired`).
 *
 * Pure TypeScript with no React Native import, so vitest runs it.
 */
import type { SessionServerClient, StoppedReason } from "@nexus/kit/session-server";
import { isCloudComputer } from "@nexus/kit/session-server-protocol";
import type { LinkCarrier, LinkProblem } from "./computer-links";

/**
 * Why Gateway stopped serving this phone, in the links' terms (`computer-status.ts` puts them in words).
 * `approval_required` keeps its own words: the phone waits for an approval and deletes nothing.
 */
const STOPPED: Record<StoppedReason, LinkProblem> = { signed_out: "phone_signed_out", revoked: "access_ended", forbidden: "forbidden", approval_required: "approval_required" };

/** `allowed`: this phone may use the session server now (the switch, and the person's consent). */
export function serverCarrier(connection: SessionServerClient, allowed: () => boolean): LinkCarrier {
  const serves = (computerId: string) => allowed() && connection.serves && !!connection.computer(computerId);
  // A cloud machine: Gateway runs its sessions and takes their commands. No device link reaches it, and Gateway sends
  // no control state for it: its sessions take commands whenever Gateway serves them.
  const cloud = (computerId: string) => serves(computerId) && isCloudComputer(connection.computer(computerId));
  return {
    serves,
    linkless: cloud,
    online: (computerId) => serves(computerId) && connection.computer(computerId)?.online === true,
    state(computerId) {
      if (!allowed()) return undefined;
      const state = connection.state;
      // Gateway refused this phone: the same words as a link's refusal, for every computer.
      if (state.kind === "stopped") return { kind: "error", reason: STOPPED[state.reason] };
      if (!serves(computerId)) return undefined;
      return { kind: connection.computer(computerId)?.online ? "relay" : "offline" };
    },
    subscribe: (listener) => connection.subscribe(listener),
    request: (computerId, request, options) => connection.request(computerId, request, options),
    command(computerId, input, onState) {
      const { id, done } = connection.command({ ...(input.id ? { id: input.id } : {}), computerId, sessionId: input.threadId, action: input.action }, (state, reason) => {
        if (state === "claimed") onState?.("claimed", reason);
      });
      // Gateway stores it, and the connection sends it again under this id until it ends: it may run, as a sent one may.
      return {
        id,
        sent: true,
        done: done.then((result) => result.state === "expired" ? { state: "rejected" as const, reason: "expired" } : { state: result.state, ...(result.reason ? { reason: result.reason } : {}) }),
      };
    },
    watch(computerId, threadId, after, listener) {
      return connection.watch(computerId, threadId, after, {
        ...(listener.events ? { events: listener.events } : {}),
        ...(listener.control ? { control: (control) => listener.control!({ threadId: control.sessionId, enabled: control.enabled, ...(control.reason ? { reason: control.reason } : {}) }) } : {}),
        ...(listener.thread ? { thread: (thread) => listener.thread!({ ...thread, threadId: thread.sessionId }) } : {}),
        ...(listener.error ? { error: listener.error } : {}),
      });
    },
    control(computerId, threadId) {
      if (cloud(computerId)) return { threadId, enabled: true };
      const control = connection.control(computerId, threadId);
      return control ? { threadId, enabled: control.enabled, ...(control.reason ? { reason: control.reason } : {}) } : undefined;
    },
    holds: (computerId, threadId) => serves(computerId) && !!connection.thread(computerId, threadId),
  };
}
