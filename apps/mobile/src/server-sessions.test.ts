import { syncedTimeline } from "@nexus/kit/synced-timeline";
import { describe, expect, it } from "vitest";
import { NOTHING_SERVED, openServerEvent, servedCloud, serverRows, serverSyncedThread, serverTitle, unservedCloudRows, withMachineName, withServed } from "./server-sessions";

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

  it("lists a cloud session as a computer's, under its machine's name", () => {
    const cloudThread = { computerId: "cm_01HZX", sessionId: "cs_01HZY", lastSeq: 3, status: "idle", archived: false, title: "Fix CI", projectName: "acme/api", agent: "claude", origin: { kind: "cloud", machineId: "cm_01HZX" }, updatedAt: Date.UTC(2026, 11, 16) };
    const computers = [{ computerId: "mac", name: "MacBook", online: true }, { computerId: "cm_01HZX", name: "Build box", online: false, kind: "cloud" }];
    const named = withMachineName(cloudThread, computers);
    expect(named.origin).toEqual({ kind: "cloud", machineId: "cm_01HZX", name: "Build box" });
    expect(serverTitle(named)).toEqual({ state: "open", title: { title: "Fix CI", projectName: "acme/api", origin: { kind: "cloud", machineId: "cm_01HZX", name: "Build box" } } });
    expect(serverRows([named], "")).toMatchObject([{ source: "synced", id: "cs_01HZY", origin: { kind: "cloud", machineId: "cm_01HZX", name: "Build box" }, thread: { threadId: "cs_01HZY", agent: "claude", status: null } }]);
    // A computer's session, a named origin, and a machine Gateway does not name stay as they are.
    expect(withMachineName(thread, computers)).toBe(thread);
    const own = { ...cloudThread, origin: { kind: "cloud", machineId: "cm_01HZX", name: "Mine" } };
    expect(withMachineName(own, computers)).toBe(own);
    expect(withMachineName(cloudThread, [])).toBe(cloudThread);
  });

  it("serves the cloud list's sessions once Gateway names a cloud machine, and only the unlisted ones before", () => {
    const rows = [{ key: "a", sessionId: "cs_1" }, { key: "b", sessionId: "cs_2" }, { key: "c", sessionId: null }];
    const listed = [{ computerId: "cm_1", sessionId: "cs_1", lastSeq: 0 }];
    const mac = { computerId: "mac", name: "MacBook", online: true };
    const machine = { computerId: "cm_1", name: "", online: true, kind: "cloud" };
    // Not serving (an end-to-end organization, the server off): the cloud list as it is.
    expect(servedCloud(false, [machine], listed)).toBe(NOTHING_SERVED);
    expect(unservedCloudRows(rows, NOTHING_SERVED)).toBe(rows);
    // Serving computers only: a cloud session it lists shows once, as the served row.
    const some = servedCloud(true, [mac], listed);
    expect(some.all).toBe(false);
    expect(unservedCloudRows(rows, some).map((row) => row.key)).toEqual(["b", "c"]);
    // A cloud machine among the computers: every cloud session is served, and the cloud list shows none.
    const all = servedCloud(true, [mac, machine], listed);
    expect(all.all).toBe(true);
    expect(unservedCloudRows(rows, all)).toEqual([]);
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
