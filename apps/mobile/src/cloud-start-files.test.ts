import { afterEach, describe, expect, it, vi } from "vitest";
import { cloudStartFiles, keepCloudStartFiles } from "./cloud-start-files";

const files = [{ name: "notes.txt", mimeType: "text/plain", bytes: new Uint8Array([65]) }];
const machine = { id: "cm_1", state: "ready", hostOnline: true } as const;
const ready = { state: "running", machine, threadId: "t_1" } as const;
const target = { sessionId: "cs_1", machineId: "cm_1", threadId: "t_1" };

afterEach(() => vi.useRealTimers());

describe("files for a new Cloud session", () => {
  it("waits until the host is online and the thread exists, then sends one follow-up", async () => {
    vi.useFakeTimers();
    const core = { cloudSession: vi.fn()
      .mockResolvedValueOnce({ ...ready, machine: { ...machine, hostOnline: false } })
      .mockResolvedValueOnce({ ...ready, threadId: null })
      .mockResolvedValue(ready) };
    const send = vi.fn(async () => undefined);
    keepCloudStartFiles(core, "cs_1", files, send);
    const start = cloudStartFiles(core, "cs_1");
    expect(start?.snapshot()).toEqual({ kind: "waiting" });
    await vi.advanceTimersByTimeAsync(3_000);
    expect(send).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(3_000);
    expect(core.cloudSession.mock.calls.map(([id]) => id)).toEqual(["cs_1", "cs_1", "cs_1"]);
    expect(send).toHaveBeenCalledExactlyOnceWith(target, "Files for this task", files, false);
    expect(cloudStartFiles(core, "cs_1")).toBeUndefined();
  });

  it("bounds a stuck session read and keeps its files for an explicit retry", async () => {
    vi.useFakeTimers();
    let resolveLate: (session: typeof ready) => void = () => undefined;
    const late = new Promise<typeof ready>((resolve) => { resolveLate = resolve; });
    const core = { cloudSession: vi.fn()
      .mockReturnValueOnce(late)
      .mockResolvedValue({ ...ready, machine: { ...machine, state: "sleeping", hostOnline: false } }) };
    const send = vi.fn(async () => undefined);
    keepCloudStartFiles(core, "cs_1", files, send);
    await vi.advanceTimersByTimeAsync(60_000);
    const start = cloudStartFiles(core, "cs_1");
    expect(start?.snapshot()).toEqual({ kind: "failed", message: "Could not send your files. The machine took too long to start." });
    expect(core.cloudSession.mock.calls[0]?.[1].aborted).toBe(true);
    resolveLate(ready);
    await vi.advanceTimersByTimeAsync(0);
    expect(send).not.toHaveBeenCalled();
    start?.retry();
    start?.retry();
    await vi.advanceTimersByTimeAsync(0);
    expect(send).toHaveBeenCalledExactlyOnceWith(target, "Files for this task", files, false);
    expect(cloudStartFiles(core, "cs_1")).toBeUndefined();
  });

  it("keeps the same files after a send error and retries only when asked", async () => {
    vi.useFakeTimers();
    const core = { cloudSession: vi.fn(async () => ready) };
    const send = vi.fn(async () => undefined).mockRejectedValueOnce(new Error("The upload failed."));
    keepCloudStartFiles(core, "cs_1", files, send);
    await vi.advanceTimersByTimeAsync(60_000);
    const start = cloudStartFiles(core, "cs_1");
    expect(start?.snapshot()).toEqual({ kind: "failed", message: "Could not send your files. The upload failed." });
    expect(send).toHaveBeenCalledTimes(1);
    start?.retry();
    await vi.advanceTimersByTimeAsync(0);
    expect(send).toHaveBeenLastCalledWith(target, "Files for this task", files, false);
    expect(send).toHaveBeenCalledTimes(2);
    expect(cloudStartFiles(core, "cs_1")).toBeUndefined();
  });
});
