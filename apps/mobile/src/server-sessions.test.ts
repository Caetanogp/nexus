import { syncedTimeline } from "@nexus/kit/synced-timeline";
import { describe, expect, it } from "vitest";
import { openServerEvent, serverRows, serverSyncedThread, serverTitle, withServed } from "./server-sessions";

const thread = { computerId: "mac", sessionId: "s1", lastSeq: 7, title: "Fix the build", projectName: "nexus", status: "running", model: "m", updatedAt: Date.UTC(2026, 11, 16) };

describe("sessions from the session server", () => {
  it("lists a session with its title open, and nothing to unlock", () => {
    expect(serverTitle(thread)).toEqual({ state: "open", title: { title: "Fix the build", projectName: "nexus" } });
    expect(serverSyncedThread(thread, "p1")).toMatchObject({ threadId: "s1", personId: "p1", status: "running", model: "m", lastSeq: 7, keyVersion: null });
    expect(serverSyncedThread({ ...thread, lastSeq: -1, status: "idle" }, "p1")).toMatchObject({ lastSeq: null, status: null, lastEventAt: null });
  });

  it("lists a session both sources hold once, as the server's row, newest first, and leaves archived ones out", () => {
    const sealed = serverRows([{ ...thread, title: "old" }], "p1").map((row) => ({ ...row, updatedAt: "2026-01-01T00:00:00.000Z" }));
    const older = serverRows([{ ...thread, sessionId: "s0", updatedAt: 0 }], "p1");
    const rows = withServed([...sealed, ...older], serverRows([thread, { ...thread, sessionId: "gone", archived: true }], "p1"));
    expect(rows.map((row) => [row.id, row.updatedAt])).toEqual([["s1", "2026-12-16T00:00:00.000Z"], ["s0", "1970-01-01T00:00:00.000Z"]]);
  });

  it("shows a too-large placeholder as a note with its size, never as an error", () => {
    const opened = openServerEvent({ seq: 3, at: 5, kind: "omitted", reason: "too_large", bytes: 300 * 1024 }, { localId: "", title: "Fix the build", projectName: "nexus", projectPath: "" });
    const { events } = syncedTimeline([opened]);
    expect(events).toEqual([{ kind: "notice", text: "This message was too large to sync (300 KB)", at: 5 }]);
  });

  it("opens a plain event as the device link sends it", () => {
    const opened = openServerEvent({ seq: 4, at: 9, thread: { title: "T", project_name: "p" }, event: { kind: "text", text: "hello" } }, { localId: "", title: "", projectName: "", projectPath: "" });
    expect(opened).toMatchObject({ state: "open", seq: 4, thread: { title: "T", projectName: "p" }, event: { kind: "text", text: "hello" } });
  });
});
