import { ed25519 } from "@noble/curves/ed25519.js";
import { describe, expect, it } from "vitest";
import type { E2eDevice } from "./api";
import { CoreError } from "./core-client";
import { gatewayDeviceTrust } from "./device-trust";
import { b64u } from "./e2e";
import { base64 } from "./link/protocol";
import {
  loadMachineDevices, type MachineDevice, MachineDeviceList, machineDeviceKey, MACHINE_DEVICES_REFRESH_MS, readMachineDevices,
  sameMachineMessage, vouchedDevices,
} from "./machine-devices";

const scope = { gatewayOrigin: "https://gw.example", tenantId: "tenant-1", personId: "person-1" };
const computerId = "11111111-1111-4111-8111-111111111111";
const verify = async (key: Uint8Array, message: Uint8Array, signature: Uint8Array) => ed25519.verify(signature, message, key);

const phone = ed25519.keygen();
const runner = ed25519.keygen();
const cli = ed25519.keygen();
const oldRunner = ed25519.keygen();
const stranger = ed25519.keygen();

const row = (id: string, key: { publicKey: Uint8Array }, state: E2eDevice["state"] = "trusted"): E2eDevice => ({
  id, name: id, kind: "device", state, encryptionKey: b64u(new Uint8Array(32).fill(id.length)), signingKey: b64u(key.publicKey),
  approvedBy: null, approvalSignature: null, createdAt: "2026-11-01T00:00:00Z", approvedAt: "2026-11-01T00:00:00Z", revokedAt: null,
});

const listed = (overrides: Partial<Record<string, E2eDevice["state"]>> = {}) => [
  row("dev_phone", phone), row("dev_runner", runner, overrides.dev_runner), row("dev_cli", cli, overrides.dev_cli), row("dev_old", oldRunner),
];

/** This phone's trust, derived from the list as a phone that follows Gateway's trust derives it. */
const trustOf = (devices: E2eDevice[]) => gatewayDeviceTrust(devices, { id: "dev_phone", encryptionKey: devices[0]!.encryptionKey, signingKey: devices[0]!.signingKey });

function vouch(input: { runnerId?: string; runnerKey?: Uint8Array; deviceId?: string; deviceKey?: Uint8Array; signedScope?: typeof scope; issuedAt?: string } = {}): MachineDevice {
  const fields = { computerId, runnerDeviceId: input.runnerId ?? "dev_runner", deviceId: input.deviceId ?? "dev_cli", issuedAt: input.issuedAt ?? "2026-12-17T10:00:00Z" };
  const message = new TextEncoder().encode(sameMachineMessage(input.signedScope ?? scope, fields));
  return {
    ...fields,
    runnerSignature: base64(ed25519.sign(message, input.runnerKey ?? runner.secretKey)),
    deviceSignature: base64(ed25519.sign(message, input.deviceKey ?? cli.secretKey)),
  };
}

const check = (rows: MachineDevice[], devices = listed(), trust: Parameters<typeof vouchedDevices>[0]["trust"] = trustOf(devices), runnerDeviceId = "dev_runner") =>
  vouchedDevices({ rows, scope, computerId, runnerDeviceId, devices, trust, verify });

describe("vouchedDevices", () => {
  it("accepts a device the runner vouches for, with the device's own key", async () => {
    const vouched = await check([vouch()]);
    expect([...vouched.keys()]).toEqual(["dev_cli"]);
    expect(vouched.get("dev_cli")).toEqual(cli.publicKey);
  });

  it("refuses a stranger's device: not in this phone's list, or listed but not in its trust", async () => {
    expect((await check([vouch({ deviceId: "dev_stranger", deviceKey: stranger.secretKey })])).size).toBe(0);
    const devices = listed();
    const trust = trustOf(devices);
    trust.trusted.delete("dev_cli");
    expect((await check([vouch()], devices, trust)).size).toBe(0);
  });

  it("refuses a forged or swapped signature, and a changed time", async () => {
    const good = vouch();
    expect((await check([vouch({ runnerKey: stranger.secretKey })])).size).toBe(0);
    expect((await check([vouch({ deviceKey: stranger.secretKey })])).size).toBe(0);
    expect((await check([{ ...good, runnerSignature: good.deviceSignature, deviceSignature: good.runnerSignature }])).size).toBe(0);
    expect((await check([{ ...good, issuedAt: "2026-12-17T10:00:01Z" }])).size).toBe(0);
    expect((await check([{ ...good, runnerSignature: "not base64!" }])).size).toBe(0);
  });

  it("refuses a pending or revoked device, and a revoked runner", async () => {
    for (const state of ["pending", "revoked"] as const) {
      expect((await check([vouch()], listed({ dev_cli: state }))).size).toBe(0);
      expect((await check([vouch()], listed({ dev_runner: state }))).size).toBe(0);
    }
  });

  it("refuses a row whose runner is not the computer's runner now", async () => {
    // The desktop was set up again with a new device key: the old runner's vouch no longer counts.
    const stale = vouch({ runnerId: "dev_old", runnerKey: oldRunner.secretKey });
    expect((await check([stale])).size).toBe(0);
    expect((await check([stale], listed(), undefined, "dev_old")).size).toBe(1);
  });

  it("refuses a row signed for another Gateway origin, tenant or person", async () => {
    for (const signedScope of [{ ...scope, gatewayOrigin: "https://other.example" }, { ...scope, tenantId: "tenant-2" }, { ...scope, personId: "person-2" }]) {
      expect((await check([vouch({ signedScope })])).size).toBe(0);
    }
  });

  it("refuses a row for another computer, and one that names the runner itself", async () => {
    expect((await check([{ ...vouch(), computerId: "22222222-2222-4222-8222-222222222222" }])).size).toBe(0);
    expect((await check([vouch({ deviceId: "dev_runner", deviceKey: runner.secretKey })])).size).toBe(0);
  });
});

describe("Gateway's list", () => {
  it("reads rows and drops malformed ones", () => {
    const good = vouch();
    expect(readMachineDevices({ machineDevices: [good, { ...good, deviceId: 7 }, { ...good, issuedAt: "" }, null] })).toEqual([good]);
    expect(readMachineDevices({ machineDevices: "no" })).toEqual([]);
  });

  it("reads a 404 from an older Gateway as no devices, and passes other errors on", async () => {
    await expect(loadMachineDevices(async () => { throw new CoreError(404, "Not found"); })).resolves.toEqual([]);
    await expect(loadMachineDevices(async () => { throw new CoreError(403, "person_required", "person_required"); })).rejects.toMatchObject({ status: 403 });
  });

  it("reads the list again at most once per interval", async () => {
    let now = 0;
    let reads = 0;
    const list = new MachineDeviceList(async () => { reads++; return []; }, () => now);
    await list.current();
    await list.current();
    expect((await list.refresh()).fresh).toBe(false);
    expect(reads).toBe(1);
    now = MACHINE_DEVICES_REFRESH_MS;
    expect((await list.refresh()).fresh).toBe(true);
    expect(reads).toBe(2);
  });

  it("finds a device that a fresh read lists, after the held rows missed it", async () => {
    let now = 0;
    let rows: MachineDevice[] = [];
    const list = new MachineDeviceList(async () => rows, () => now);
    const lookup = () => machineDeviceKey(list, "dev_cli", (held) => check(held));
    expect(await lookup()).toBeUndefined();
    rows = [vouch()];
    // Too soon: the held rows answer.
    expect(await lookup()).toBeUndefined();
    now = MACHINE_DEVICES_REFRESH_MS;
    expect(await lookup()).toEqual(cli.publicKey);
  });
});
