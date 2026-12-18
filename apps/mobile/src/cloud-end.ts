import type { CloudMachine, CoreClient } from "@nexus/kit";
import type { SleepReservation } from "@nexus/kit/cloud-relay";
import { sessionMissing } from "./cloud-sessions";

type Core = Pick<CoreClient, "sleepCloudMachine" | "deleteCloudMachine" | "stopCloudSession">;

export type CloudEndTarget = { machineId: string; machineState: CloudMachine["state"]; sessionId: string | null };
// "unchecked": nothing could look for unpushed commits, so nothing was ended; the person decides.
export type CloudEndResult = { kind: "ended" } | { kind: "unpushed"; worktrees: string[] } | { kind: "unchecked" };
// "held": work holds the machine, so it was not put to sleep; `why` says what, and the person decides.
export type CloudSleepResult = { kind: "slept"; machine: CloudMachine } | { kind: "held"; why: string };

/**
 * Put to sleep, Archive and Delete. `reserveSleep` asks the machine's host first (`CloudSteer.reserveSleep`), so a sleep
 * does not cut a turn or expire a question to the person. `force` skips the checks.
 */
export function cloudEnd(
  core: Core,
  checkUnpushed?: (machineId: string) => Promise<string[]>,
  reserveSleep?: (machineId: string) => Promise<SleepReservation>,
) {
  return {
    async sleep(target: Pick<CloudEndTarget, "machineId">, { force }: { force: boolean }): Promise<CloudSleepResult> {
      if (!force && reserveSleep) {
        const reservation = await reserveSleep(target.machineId);
        if (reservation.kind === "held") return reservation;
      }
      return { kind: "slept", machine: await core.sleepCloudMachine(target.machineId) };
    },
    async end(target: CloudEndTarget, { force }: { force: boolean }): Promise<CloudEndResult> {
      const { machineId, machineState, sessionId } = target;
      if (!force && machineState !== "gone" && machineState !== "failed") {
        if (!checkUnpushed) return { kind: "unchecked" };
        const worktrees = await checkUnpushed(machineId);
        if (worktrees.length) return { kind: "unpushed", worktrees };
      }

      try {
        await core.deleteCloudMachine(machineId);
      } catch (error) {
        if (!sessionMissing(error)) throw error;
      }
      // Gateway may still have a start in progress after the machine is gone.
      if (sessionId?.startsWith("cs_")) await core.stopCloudSession(sessionId).catch(() => undefined);
      return { kind: "ended" };
    },
  };
}
