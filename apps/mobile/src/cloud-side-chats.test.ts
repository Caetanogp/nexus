import type { RelaySideChat } from "@nexus/kit/cloud-relay";
import { describe, expect, it, vi } from "vitest";
import { cloudSideChats, sideChatNeedsYou, sideChatTranscript } from "./cloud-side-chats";

const target = { sessionId: "cs_1", machineId: "cm_1", threadId: "t_main" };

const side = (fields: Partial<RelaySideChat> = {}): RelaySideChat => ({
  id: "t_side", title: "Side chat", createdAt: 100, sideChat: true, sourceThreadId: target.threadId, status: "idle", ...fields,
});

function route() {
  const call = vi.fn<(name: string, args: Record<string, unknown>) => Promise<unknown>>();
  const host = vi.fn(async () => ({ call, open: () => true, close: () => {} }));
  return { chats: cloudSideChats({ host }, target), call, host };
}

describe("cloud side chats", () => {
  it("shows only this session's side chats, newest first, with the host's waiting status", async () => {
    const { chats, call } = route();
    call.mockResolvedValueOnce([
      side({ id: "t_older", createdAt: 90, status: "approval" }),
      side({ id: "t_other", sourceThreadId: "t_other_main", createdAt: 110 }),
      side({ id: "t_recent" }),
      { id: "t_fork", sourceThreadId: target.threadId },
    ]);
    const entries = await chats.list();
    expect(entries.map((entry) => [entry.id, sideChatNeedsYou(entry)])).toEqual([["t_recent", false], ["t_older", true]]);
  });

  it("advances past copied parent events and shows only the side chat's questions and answers", async () => {
    const { chats, call } = route();
    const chat = side();
    const row = (seq: number, at: number, event: { kind: string; text?: string; parent?: string }) => ({ threadId: chat.id, seq, at, event });
    call.mockResolvedValueOnce([
      row(1, 90, { kind: "user", text: "Main session prompt" }),
      row(2, 91, { kind: "text", text: "Main session answer" }),
    ]);
    const first = await chats.read(chat);
    expect(first).toEqual({ afterSeq: 2, events: [] });
    call.mockResolvedValueOnce([
      row(3, 115, { kind: "user", text: "What changed?" }),
      row(4, 116, { kind: "turnStart" }),
      row(5, 117, { kind: "text", text: "Tool output", parent: "tool_1" }),
      row(6, 118, { kind: "text", text: "**Auth** changed." }),
    ]);
    const second = await chats.read(chat, first);
    expect(call).toHaveBeenLastCalledWith("wb_thread_events", { threadId: chat.id, afterSeq: 2 });
    expect(sideChatTranscript(chat, second.events)).toMatchObject({
      working: true,
      messages: [{ kind: "user", text: "What changed?" }, { kind: "text", text: "**Auth** changed." }],
    });
  });

  it("rejects a host response that names the parent as the new side chat", async () => {
    const { chats, call } = route();
    call.mockResolvedValueOnce(side({ id: target.threadId }));
    await expect(chats.start()).rejects.toThrow("This side chat belongs to a different session.");
  });

  it("does not connect or send a message for a side chat from another session", async () => {
    const { chats, host } = route();
    await expect(chats.send(side({ sourceThreadId: "t_other" }), "What changed?")).rejects.toThrow("This side chat belongs to a different session.");
    expect(host).not.toHaveBeenCalled();
  });

  it("sends only to the new side chat and returns the host's close result", async () => {
    const { chats, call } = route();
    call.mockResolvedValueOnce(side()).mockResolvedValueOnce(null).mockResolvedValueOnce(true);
    const chat = await chats.start();
    await chats.send(chat, "What changed?");
    await expect(chats.close(chat)).resolves.toBe(true);
    expect(call.mock.calls).toEqual([
      ["wb_side_chat", { threadId: target.threadId }],
      ["wb_send", { threadId: chat.id, text: "What changed?", images: [], files: [], queued: true }],
      ["wb_side_chat_close", { threadId: chat.id }],
    ]);
  });
});
