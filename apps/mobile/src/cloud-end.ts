import type { CloudMachine, CoreClient } from "@nexus/kit";
import { sessionMissing } from "./cloud-sessions";

type Core = Pick<CoreClient, "sleepCloudMachine" | "deleteCloudMachine" | "stopCloudSession">;

export type CloudEndTarget = { machineId: string; machineState: CloudMachine["state"]; sessionId: string | null };
// "unchecked": nothing could look for unpushed commits, so nothing was ended; the person decides.
export type CloudEndResult = { kind: "ended" } | { kind: "unpushed"; worktrees: string[] } | { kind: "unchecked" };

export function cloudEnd(core: Core, checkUnpushed?: (machineId: string) => Promise<string[]>) {
  return {
    sleep: (target: Pick<CloudEndTarget, "machineId">) => core.sleepCloudMachine(target.machineId),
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
