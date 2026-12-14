import {
  relayApprove, relayCloseSideChat, relaySend, relaySideChats, relayStartSideChat, relayThreadEvents,
  type RelayApproval, type RelaySideChat, type RelayThreadEvent,
} from "@nexus/kit/cloud-relay";
import { pendingCodeApprovals } from "@nexus/kit/remote-control";
import type { OpenedEvent } from "@nexus/kit/synced-sessions";
import { syncedTimeline } from "@nexus/kit/synced-timeline";
import { turnOpen } from "./cloud-sessions";
import type { CloudSteer, SteerTarget } from "./cloud-steer";

export type SideChatRead = { afterSeq: number; events: RelayThreadEvent[] };

/** Both kinds of cloud session use the host. Gateway's side chat contract is unavailable here. */
export function cloudSideChats(steer: Pick<CloudSteer, "host">, target: SteerTarget) {
  const host = () => steer.host(target);
  const isChild = (chat: RelaySideChat) => chat.sourceThreadId === target.threadId && chat.id !== target.threadId;
  const childId = (chat: RelaySideChat) => {
    if (!isChild(chat)) throw new Error("This side chat belongs to a different session.");
    return chat.id;
  };
  return {
    async list() {
      return (await relaySideChats(await host())).filter(isChild).sort((a, b) => b.createdAt - a.createdAt || b.id.localeCompare(a.id));
    },
    async start() {
      const relay = await host();
      if (!target.threadId) throw new Error("The session's thread is not ready.");
      const chat = await relayStartSideChat(relay, target.threadId);
      childId(chat);
      return chat;
    },
    async read(chat: RelaySideChat, held?: SideChatRead): Promise<SideChatRead> {
      const id = childId(chat);
      const afterSeq = held?.afterSeq ?? 0;
      const fresh = await relayThreadEvents(await host(), { threadId: id, afterSeq });
      if (!fresh.length && held) return held;
      return {
        afterSeq: fresh.at(-1)?.seq ?? afterSeq,
        // A fork retains the copied messages' original times. They only inform the side chat's agent.
        events: [...(held?.events ?? []), ...fresh.filter((row) => row.at >= chat.createdAt)],
      };
    },
    async send(chat: RelaySideChat, message: string) {
      const id = childId(chat);
      await relaySend(await host(), id, message, true);
    },
    async approve(chat: RelaySideChat, approval: RelayApproval) {
      const id = childId(chat);
      await relayApprove(await host(), id, approval);
    },
    async close(chat: RelaySideChat) {
      const id = childId(chat);
      return relayCloseSideChat(await host(), id);
    },
  };
}

export type CloudSideChats = ReturnType<typeof cloudSideChats>;

export function sideChatNeedsYou(chat: RelaySideChat): boolean {
  return chat.status === "approval";
}

export function sideChatTranscript(chat: RelaySideChat, rows: readonly RelayThreadEvent[]) {
  const thread = { localId: chat.id, title: chat.title, projectName: "", projectPath: "" };
  const opened = rows.map(({ seq, at, event }): OpenedEvent => ({ state: "open", seq: seq - 1, at, thread, event }));
  const { events } = syncedTimeline(opened);
  const messages = events.flatMap((event) =>
    event.kind === "user" || (event.kind === "text" && !event.parent) ? [{ kind: event.kind, text: event.text }] : []);
  const last = events.findLast((event) => event.kind === "user" || event.kind === "turnStart" || event.kind === "turnEnd" || event.kind === "error");
  const error = last?.kind === "error" ? last.text : last?.kind === "turnEnd" && last.status === "error" ? last.error || "The side chat failed." : undefined;
  return { messages, working: turnOpen(events), approvals: pendingCodeApprovals(events), error };
}
