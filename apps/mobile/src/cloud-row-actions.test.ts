import { sessionKey } from "@nexus/kit/session-history";
import { describe, expect, it, vi } from "vitest";
import type { CloudEndResult, CloudEndTarget } from "./cloud-end";
import { canRename, canSleep, cloudEndTarget, cloudPinId, cloudRowActionKeys, endCloudRows, nextCloudPins, splitCloudPins } from "./cloud-row-actions";
import type { CloudRow } from "./cloud-sessions";

type Row = Pick<CloudRow, "key" | "sessionId" | "machineId" | "machineState" | "threadId" | "asleep" | "rootId">;
const row = (fields: Partial<Row> = {}): Row => ({
  key: "cloud:cm_1", sessionId: "cs_1", machineId: "cm_1", machineState: "ready", threadId: "t_1", asleep: false, rootId: null, ...fields,
});

describe("a cloud row's long-press menu", () => {
  it("offers Pin, Rename, Put to sleep, Archive and Delete while the machine is up, in that order", () => {
    expect(cloudRowActionKeys(row())).toEqual(["pin", "rename", "sleep", "archive", "delete"]);
  });

  it("adds Archive with subsessions to a root that shows subsessions", () => {
    expect(cloudRowActionKeys(row(), 2)).toEqual(["pin", "rename", "sleep", "archive", "archive-all", "delete"]);
  });

  it("drops Put to sleep and Rename while the machine sleeps, so neither wakes it", () => {
    const asleep = row({ machineState: "sleeping", asleep: true });
    expect(cloudRowActionKeys(asleep)).toEqual(["pin", "archive", "delete"]);
    expect([canSleep(asleep), canRename(asleep)]).toEqual([false, false]);
  });

  it("hides Rename for a row with no thread, and every end for a row with no machine yet", () => {
    expect(cloudRowActionKeys(row({ threadId: null }))).toEqual(["pin", "sleep", "archive", "delete"]);
    expect(cloudRowActionKeys(row({ machineId: null, machineState: null }), 1)).toEqual(["pin"]);
  });

  it("ends a row's machine, and treats a state it has not read as a live machine so the warning shows", () => {
    expect(cloudEndTarget(row({ machineState: "gone" }))).toEqual({ machineId: "cm_1", machineState: "gone", sessionId: "cs_1" });
    expect(cloudEndTarget(row({ machineState: undefined }))?.machineState).toBe("ready");
    expect(cloudEndTarget(row({ machineId: null }))).toBeNull();
  });
});

describe("cloud pins", () => {
  it("keys a cloud pin as its row, so the pins and the rows match", () => {
    expect(sessionKey({ source: "cloud", id: cloudPinId(row()) })).toBe("cloud:cm_1");
    expect(sessionKey({ source: "cloud", id: cloudPinId({ key: "cloud:cs_9" }) })).toBe("cloud:cs_9");
  });

  it("puts the newest pin first, once, and drops an unpinned one", () => {
    expect(nextCloudPins(["cloud:a", "cloud:b"], "cloud:b", true)).toEqual(["cloud:b", "cloud:a"]);
    expect(nextCloudPins(["cloud:a", "cloud:b"], "cloud:a", false)).toEqual(["cloud:b"]);
    expect(nextCloudPins([], "cloud:a", false)).toEqual([]);
  });

  it("takes pinned rows out of the groups in the pins' order, each root with its subsessions", () => {
    const root = row({ key: "cloud:root", sessionId: "cs_root" });
    const child = row({ key: "cloud:child", sessionId: "cs_child", rootId: "cs_root" });
    const other = row({ key: "cloud:other", sessionId: "cs_other" });
    const lone = row({ key: "cloud:lone", sessionId: "cs_lone", rootId: "cs_other" });
    const split = splitCloudPins([root, child, other, lone], ["cloud:lone", "chat:c_1", "cloud:root", "cloud:gone"]);
    expect(split.pinned.map(({ row, children }) => [row.key, children.map(({ key }) => key)])).toEqual([
      ["cloud:lone", []],
      ["cloud:root", ["cloud:child"]],
    ]);
    expect(split.rest.map(({ key }) => key)).toEqual(["cloud:other"]);
  });
});

describe("ending several cloud rows", () => {
  const ended: CloudEndResult = { kind: "ended" };

  it("ends the rows it may, and holds the ones that need a confirmation with their worktrees", async () => {
    const gone = row({ key: "cloud:gone", machineId: "cm_gone", machineState: "gone" });
    const live = row({ key: "cloud:live", machineId: "cm_live" });
    const end = vi.fn(async (target: CloudEndTarget): Promise<CloudEndResult> =>
      target.machineState === "gone" ? ended : { kind: "unpushed", worktrees: [`/w/${target.machineId}`] });
    const result = await endCloudRows(end, [gone, live, row({ key: "cloud:none", machineId: null })], false);
    expect(result).toEqual({ ended: [gone], held: [live], worktrees: ["/w/cm_live"] });
    expect(end).toHaveBeenCalledTimes(2);
  });

  it("passes force on, and stops at the first error with the rows ended before it", async () => {
    const first = row({ key: "cloud:a", machineId: "cm_a" });
    const second = row({ key: "cloud:b", machineId: "cm_b" });
    const third = row({ key: "cloud:c", machineId: "cm_c" });
    const failure = new Error("offline");
    const end = vi.fn(async (target: CloudEndTarget) => {
      if (target.machineId === "cm_b") throw failure;
      return ended;
    });
    expect(await endCloudRows(end, [first, second, third], true)).toEqual({ ended: [first], held: [], worktrees: [], error: failure });
    expect(end.mock.calls.map(([target, options]) => [target.machineId, options.force])).toEqual([["cm_a", true], ["cm_b", true]]);
  });
});
