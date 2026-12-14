import { CoreError, newIdempotencyKey, type CloudLinkRequest, type CloudMachineState, type CoreClient } from "@nexus/kit";
import { cloudError, sessionMissing } from "./cloud-sessions";
import { forwardedUrl, type Preview } from "./session-output";

type Core = Pick<CoreClient, "cloudMachine" | "wakeCloudMachine" | "cloudMachineLink">;

const WAKE_LOOKS = 20;
const WAKE_EVERY_MS = 3_000;
export const MACHINE_GONE = "This session's machine is gone.";

export class CloudLinkProblem extends Error {}

export const machineGone = (state: CloudMachineState) => state === "failed" || state === "gone";
export const machineNeedsWake = (state: CloudMachineState) => state === "sleeping" || state === "stopping";

/**
 * A link the phone can open for a cloud session's preview: the port forwarded from its machine, with the page the agent
 * opened. A sleeping machine wakes for it first (DESIGN.md, Summary: "A sleeping computer wakes for it"), while the card
 * says "Starting the preview…". The dev server itself may not have outlived the sleep; the page then says so.
 */
export async function cloudPreviewLink(core: Core, machineId: string, preview: Preview, wait?: (ms: number) => Promise<void>): Promise<string> {
  const url = await cloudLink(core, machineId, { kind: "port", port: preview.port }, wait);
  return forwardedUrl(url, preview);
}

export function cloudDesktopLink(core: Core, machineId: string, wait?: (ms: number) => Promise<void>): Promise<string> {
  return cloudLink(core, machineId, { kind: "desktop" }, wait);
}

export function desktopWatchError(error: unknown): string {
  if (error instanceof CoreError && error.code === "cloud_trial_no_links") return "The cloud trial can't open the desktop.";
  if (sessionMissing(error)) return MACHINE_GONE;
  return cloudError(error, "session");
}

async function cloudLink(core: Core, machineId: string, request: CloudLinkRequest, wait = (ms: number) => new Promise<void>((done) => setTimeout(done, ms))): Promise<string> {
  let machine = await core.cloudMachine(machineId);
  if (machineGone(machine.state)) throw new CloudLinkProblem(MACHINE_GONE);
  if (machineNeedsWake(machine.state)) await core.wakeCloudMachine(machineId, newIdempotencyKey());
  for (let look = 0; machine.state !== "ready"; look++) {
    if (look >= WAKE_LOOKS) throw new CloudLinkProblem("The machine didn't wake in time. Try again.");
    await wait(WAKE_EVERY_MS);
    machine = await core.cloudMachine(machineId);
    if (machineGone(machine.state)) throw new CloudLinkProblem(MACHINE_GONE);
  }
  const link = await core.cloudMachineLink(machineId, request, newIdempotencyKey());
  return link.url;
}
