import { CoreError, type CoreClient } from "@nexus/kit";
import type { SleepReservation } from "@nexus/kit/cloud-relay";
import { expect, it, vi } from "vitest";
import { cloudEnd, type CloudEndTarget } from "./cloud-end";

const target: CloudEndTarget = { machineId: "cm_1", machineState: "ready", sessionId: "cs_1" };

function setup() {
  const core = {
    sleepCloudMachine: vi.fn<CoreClient["sleepCloudMachine"]>(),
    deleteCloudMachine: vi.fn<CoreClient["deleteCloudMachine"]>().mockResolvedValue({ id: "cm_1", deleted: true }),
    stopCloudSession: vi.fn<CoreClient["stopCloudSession"]>().mockRejectedValue(new CoreError(404, "no such session")),
  };
  const check = vi.fn<(machineId: string) => Promise<string[]>>().mockResolvedValue([]);
  return { core, check, flow: cloudEnd(core, check) };
}

it("puts the machine to sleep without checking work or ending the session", async () => {
  const { core, check, flow } = setup();
  await flow.sleep(target, { force: false });
  expect(core.sleepCloudMachine).toHaveBeenCalledWith("cm_1");
  expect(check).not.toHaveBeenCalled();
  expect(core.deleteCloudMachine).not.toHaveBeenCalled();
  expect(core.stopCloudSession).not.toHaveBeenCalled();
});

it("reserves the machine before it sleeps, and leaves it awake while work holds it", async () => {
  const { core } = setup();
  const reserve = vi.fn<(machineId: string) => Promise<SleepReservation>>().mockResolvedValue({ kind: "reserved" });
  const flow = cloudEnd(core, undefined, reserve);
  await expect(flow.sleep(target, { force: false })).resolves.toMatchObject({ kind: "slept" });
  expect(reserve).toHaveBeenCalledBefore(core.sleepCloudMachine);

  core.sleepCloudMachine.mockClear();
  reserve.mockResolvedValue({ kind: "held", why: "This machine is still in use: an agent is working." });
  await expect(flow.sleep(target, { force: false })).resolves.toEqual({ kind: "held", why: "This machine is still in use: an agent is working." });
  expect(core.sleepCloudMachine).not.toHaveBeenCalled();

  reserve.mockClear();
  await expect(flow.sleep(target, { force: true })).resolves.toMatchObject({ kind: "slept" });
  expect(reserve).not.toHaveBeenCalled();
  expect(core.sleepCloudMachine).toHaveBeenCalledWith("cm_1");
});

it("leaves the machine and session in place if it finds unpushed commits", async () => {
  const { core, check, flow } = setup();
  check.mockResolvedValue(["/worktrees/feature"]);
  await expect(flow.end(target, { force: false })).resolves.toEqual({ kind: "unpushed", worktrees: ["/worktrees/feature"] });
  expect(check).toHaveBeenCalledWith("cm_1");
  expect(core.deleteCloudMachine).not.toHaveBeenCalled();
  expect(core.stopCloudSession).not.toHaveBeenCalled();
});

it("checks a sleeping machine, then deletes it before asking Gateway to stop its session", async () => {
  const { core, check, flow } = setup();
  await expect(flow.end({ ...target, machineState: "sleeping" }, { force: false })).resolves.toEqual({ kind: "ended" });
  expect(check).toHaveBeenCalledBefore(core.deleteCloudMachine);
  expect(core.deleteCloudMachine).toHaveBeenCalledWith("cm_1");
  expect(core.deleteCloudMachine).toHaveBeenCalledBefore(core.stopCloudSession);
  expect(core.stopCloudSession).toHaveBeenCalledWith("cs_1");
});

it.each([
  ["ready", true],
  ["gone", false],
  ["failed", false],
] as const)("skips the check for a %s machine when force is %s", async (machineState, force) => {
  const { core, check, flow } = setup();
  await expect(flow.end({ ...target, machineState, sessionId: null }, { force })).resolves.toEqual({ kind: "ended" });
  expect(check).not.toHaveBeenCalled();
  expect(core.deleteCloudMachine).toHaveBeenCalledWith("cm_1");
  expect(core.stopCloudSession).not.toHaveBeenCalled();
});

it("ends nothing when checking unpushed work fails", async () => {
  const { core, check, flow } = setup();
  check.mockRejectedValue(new Error("Could not check for unpushed commits."));
  await expect(flow.end(target, { force: false })).rejects.toThrow("Could not check for unpushed commits.");
  expect(core.deleteCloudMachine).not.toHaveBeenCalled();
  expect(core.stopCloudSession).not.toHaveBeenCalled();
});

it("asks before ending when no unpushed check is available", async () => {
  const { core } = setup();
  await expect(cloudEnd(core).end(target, { force: false })).resolves.toEqual({ kind: "unchecked" });
  expect(core.deleteCloudMachine).not.toHaveBeenCalled();
  expect(core.stopCloudSession).not.toHaveBeenCalled();
});

it("still stops the Gateway session if the machine is already absent", async () => {
  const { core, flow } = setup();
  core.deleteCloudMachine.mockRejectedValue(new CoreError(404, "no such cloud machine"));
  await expect(flow.end({ ...target, machineState: "gone" }, { force: false })).resolves.toEqual({ kind: "ended" });
  expect(core.stopCloudSession).toHaveBeenCalledWith("cs_1");
});

it("does not stop the Gateway session when deletion fails", async () => {
  const { core, flow } = setup();
  core.deleteCloudMachine.mockRejectedValue(new CoreError(502, "The provider did not answer."));
  await expect(flow.end(target, { force: true })).rejects.toThrow("The provider did not answer.");
  expect(core.stopCloudSession).not.toHaveBeenCalled();
});
