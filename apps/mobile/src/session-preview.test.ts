import { CoreError, type CloudMachine, type CloudMachineState } from "@nexus/kit";
import { describe, expect, it, vi } from "vitest";
import { cloudDesktopLink, cloudPreviewLink, CloudLinkProblem, desktopWatchError } from "./session-preview";

const machine = (state: CloudMachineState): CloudMachine => ({
  id: "cm_1", sessionId: "t_1", title: null, name: "Cloud", provider: "boat", size: "default", state, error: null,
  createdAt: "2026-11-30T00:00:00Z", sleepingSince: null, stopReason: null, queuedUntil: null, hostOnline: state === "ready",
});
const preview = { url: "http://localhost:5173/settings", port: 5173, label: "localhost:5173/settings" };

function core(states: CloudMachineState[]) {
  let look = 0;
  return {
    cloudMachine: vi.fn(async () => machine(states[Math.min(look++, states.length - 1)]!)),
    wakeCloudMachine: vi.fn(async () => machine("starting")),
    cloudMachineLink: vi.fn(async () => ({ url: "https://p-5173.cm1.nexus.run", expiresAt: null })),
  };
}

describe("opening a cloud session's preview", () => {
  it("asks an awake machine for its port's link, and opens the page the agent opened", async () => {
    const client = core(["ready"]);
    expect(await cloudPreviewLink(client, "cm_1", preview, async () => undefined)).toBe("https://p-5173.cm1.nexus.run/settings");
    expect(client.wakeCloudMachine).not.toHaveBeenCalled();
    expect(client.cloudMachineLink).toHaveBeenCalledWith("cm_1", { kind: "port", port: 5173 }, expect.any(String));
  });

  it("wakes a sleeping machine first, and waits for it", async () => {
    const client = core(["sleeping", "starting", "ready"]);
    const waits: number[] = [];
    expect(await cloudPreviewLink(client, "cm_1", preview, async (ms) => { waits.push(ms); })).toBe("https://p-5173.cm1.nexus.run/settings");
    expect(client.wakeCloudMachine).toHaveBeenCalledTimes(1);
    expect(waits).toEqual([3_000, 3_000]);
  });

  it("says when the machine is gone, or does not wake in time", async () => {
    await expect(cloudPreviewLink(core(["gone"]), "cm_1", preview, async () => undefined)).rejects.toEqual(new CloudLinkProblem("This session's machine is gone."));
    await expect(cloudPreviewLink(core(["sleeping", "failed"]), "cm_1", preview, async () => undefined)).rejects.toBeInstanceOf(CloudLinkProblem);
    const slow = core(["sleeping", "starting"]);
    await expect(cloudPreviewLink(slow, "cm_1", preview, async () => undefined)).rejects.toEqual(new CloudLinkProblem("The machine didn't wake in time. Try again."));
    expect(slow.cloudMachineLink).not.toHaveBeenCalled();
  });
});

describe("opening a cloud session's desktop", () => {
  it("requests a desktop link on a ready machine and keeps the signed URL intact", async () => {
    const client = core(["ready"]);
    const url = "https://stream.example.com/desktop?token=x%2Fy#view";
    client.cloudMachineLink.mockResolvedValue({ url, expiresAt: null });
    expect(await cloudDesktopLink(client, "cm_1")).toBe(url);
    expect(client.cloudMachineLink).toHaveBeenCalledWith("cm_1", { kind: "desktop" }, expect.any(String));
    expect(client.wakeCloudMachine).not.toHaveBeenCalled();
  });

  it("wakes the machine and waits until it is ready before requesting the desktop link", async () => {
    const client = core(["sleeping", "starting", "ready"]);
    const wait = vi.fn(async () => {
      expect(client.wakeCloudMachine).toHaveBeenCalledWith("cm_1", expect.any(String));
      expect(client.cloudMachineLink).not.toHaveBeenCalled();
    });
    await cloudDesktopLink(client, "cm_1", wait);
    expect(wait.mock.calls).toEqual([[3_000], [3_000]]);
    expect(client.cloudMachineLink).toHaveBeenCalledOnce();
  });

  it("reports a machine that disappears during wake without requesting a link", async () => {
    const client = core(["sleeping", "gone"]);
    await expect(cloudDesktopLink(client, "cm_1", async () => undefined)).rejects.toThrow("This session's machine is gone.");
    expect(client.cloudMachineLink).not.toHaveBeenCalled();
  });

  it.each([
    [new CoreError(403, "Link refused.", "cloud_trial_no_links"), "The cloud trial can't open the desktop."],
    [new CoreError(404, "no such cloud machine", "not_found"), "This session's machine is gone."],
    [new CoreError(402, "Open Billing to add credit.", "budget_exceeded"), "This organization has reached its usage limit."],
  ])("shows the desktop link error as a plain fact (%s)", (error, message) => {
    expect(desktopWatchError(error)).toBe(message);
  });
});
