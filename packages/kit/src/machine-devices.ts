/**
 * Same-machine devices. A computer's runner device may vouch that another device of the same person (the `nexus` CLI,
 * for example) runs on the same machine. Gateway lists these vouches (`GET /v1/computers/machine-devices`), and the
 * phone then accepts that device on the computer's device link as it accepts the runner.
 *
 * Gateway's list is not trusted. A row counts only when all of these are true:
 *
 * - The phone rebuilds the signed text from its own Gateway origin, tenant and person, and the row's ids and time.
 * - The runner's and the device's signatures verify with keys from this phone's own trusted devices. A device that is
 *   missing, pending or revoked fails.
 * - The row's runner is the computer's runner now.
 */
import type { E2eDevice } from "./api";
import { CoreError } from "./core-client";
import type { DeviceTrust } from "./device-trust";
import { fromB64u } from "./e2e";
import { fromBase64 } from "./link/protocol";
import { holderKind } from "./pairing";

export const SAME_MACHINE_LABEL = "nexus-computer-same-machine-v1";
/** The list is read again at most this often, when the link meets a device it does not know. */
export const MACHINE_DEVICES_REFRESH_MS = 30_000;
const MAX_FIELD = 256;

/** One row of Gateway's list, as Gateway sent it. Nothing in it is trusted until {@link vouchedDevices} checks it. */
export interface MachineDevice {
  computerId: string;
  runnerDeviceId: string;
  deviceId: string;
  /** RFC 3339, exactly as the runner and the device signed it. */
  issuedAt: string;
  /** Standard base64 Ed25519 signatures over {@link sameMachineMessage}. */
  runnerSignature: string;
  deviceSignature: string;
}

/** Who the phone is: the Gateway origin it talks to (`gatewayOrigin`), and its tenant and person. */
export interface MachineScope {
  gatewayOrigin: string;
  tenantId: string;
  personId: string;
}

/** The text that the runner and the device both sign: `\n`-joined, with no newline at the end. */
export function sameMachineMessage(scope: MachineScope, row: Pick<MachineDevice, "computerId" | "runnerDeviceId" | "deviceId" | "issuedAt">): string {
  return [SAME_MACHINE_LABEL, scope.gatewayOrigin, scope.tenantId, scope.personId, row.computerId, row.runnerDeviceId, row.deviceId, row.issuedAt].join("\n");
}

const FIELDS = ["computerId", "runnerDeviceId", "deviceId", "issuedAt", "runnerSignature", "deviceSignature"] as const;

/** The rows of Gateway's answer. A malformed row is dropped; a malformed answer has no rows. */
export function readMachineDevices(body: unknown): MachineDevice[] {
  const rows = body && typeof body === "object" ? (body as { machineDevices?: unknown }).machineDevices : undefined;
  if (!Array.isArray(rows)) return [];
  return rows.flatMap((row): MachineDevice[] => {
    if (!row || typeof row !== "object") return [];
    const fields = row as Record<string, unknown>;
    if (!FIELDS.every((field) => typeof fields[field] === "string" && fields[field] !== "" && (fields[field] as string).length <= MAX_FIELD)) return [];
    const read = Object.fromEntries(FIELDS.map((field) => [field, fields[field]])) as unknown as MachineDevice;
    return [read];
  });
}

/** Reads Gateway's list. A Gateway without the route answers 404: it lists no devices. */
export async function loadMachineDevices(read: () => Promise<unknown>): Promise<MachineDevice[]> {
  try {
    return readMachineDevices(await read());
  } catch (error) {
    if (error instanceof CoreError && error.status === 404) return [];
    throw error;
  }
}

/** A device's Ed25519 key when this phone trusts it now: listed as trusted, a device, in `trust`, and not revoked. */
export function trustedSigningKey(devices: readonly E2eDevice[], trust: Pick<DeviceTrust, "trusted" | "revoked">, deviceId: string): Uint8Array | undefined {
  const device = devices.find((entry) => entry.id === deviceId);
  if (!device || device.state !== "trusted" || holderKind(device) !== "device" || !trust.trusted.has(deviceId) || trust.revoked.has(deviceId) || !device.signingKey) return undefined;
  const key = fromB64u(device.signingKey);
  return key?.length === 32 ? key : undefined;
}

export interface VouchInput {
  rows: readonly MachineDevice[];
  scope: MachineScope;
  computerId: string;
  /** The computer's runner device now. */
  runnerDeviceId: string;
  /** This phone's devices list, and the trust it verified from it. */
  devices: readonly E2eDevice[];
  trust: Pick<DeviceTrust, "trusted" | "revoked">;
  verify: (signingKey: Uint8Array, message: Uint8Array, signature: Uint8Array) => Promise<boolean>;
}

/** The devices the computer's runner vouches for, each with its Ed25519 key: only rows that pass every check. */
export async function vouchedDevices(input: VouchInput): Promise<Map<string, Uint8Array>> {
  const { rows, scope, computerId, runnerDeviceId, devices, trust, verify } = input;
  const runnerKey = trustedSigningKey(devices, trust, runnerDeviceId);
  const vouched = new Map<string, Uint8Array>();
  if (!runnerKey) return vouched;
  const checks = rows.map(async (row) => {
    if (row.computerId !== computerId || row.runnerDeviceId !== runnerDeviceId || row.deviceId === runnerDeviceId) return;
    const deviceKey = trustedSigningKey(devices, trust, row.deviceId);
    const runnerSignature = fromBase64(row.runnerSignature);
    const deviceSignature = fromBase64(row.deviceSignature);
    if (!deviceKey || runnerSignature?.length !== 64 || deviceSignature?.length !== 64) return;
    const message = new TextEncoder().encode(sameMachineMessage(scope, row));
    const [runnerSigned, deviceSigned] = await Promise.all([verify(runnerKey, message, runnerSignature), verify(deviceKey, message, deviceSignature)]);
    if (runnerSigned && deviceSigned) vouched.set(row.deviceId, deviceKey);
  });
  await Promise.all(checks);
  return vouched;
}

/**
 * The key of `deviceId` when a checked row vouches for it: the held rows first, then the list read again (at most once
 * per {@link MACHINE_DEVICES_REFRESH_MS}). `check` verifies rows with {@link vouchedDevices}; `fresh` says the list
 * was just read again, so the caller may read its devices list again too.
 */
export async function machineDeviceKey(
  list: MachineDeviceList,
  deviceId: string,
  check: (rows: MachineDevice[], fresh: boolean) => Promise<Map<string, Uint8Array>>,
): Promise<Uint8Array | undefined> {
  const held = (await check(await list.current(), false)).get(deviceId);
  if (held) return held;
  const { rows, fresh } = await list.refresh();
  return fresh ? (await check(rows, true)).get(deviceId) : undefined;
}

/**
 * Gateway's list, kept as a cache. `current` reads it once. `refresh` reads it again, at most once per
 * {@link MACHINE_DEVICES_REFRESH_MS}: call it when the link meets a device it does not know, never on each message.
 * A failed read keeps the rows held before.
 */
export class MachineDeviceList {
  private rows: MachineDevice[] | undefined;
  private readAt: number | undefined;
  private reading: Promise<MachineDevice[]> | undefined;

  constructor(
    private readonly read: () => Promise<MachineDevice[]>,
    private readonly now: () => number = Date.now,
    private readonly refreshMs = MACHINE_DEVICES_REFRESH_MS,
  ) {}

  current(): Promise<MachineDevice[]> {
    return this.rows ? Promise.resolve(this.rows) : this.load();
  }

  /** The rows read again, or the held rows when the last read was too recent. `fresh`: this call read them. */
  async refresh(): Promise<{ rows: MachineDevice[]; fresh: boolean }> {
    if (this.reading) return { rows: await this.reading, fresh: false };
    if (this.readAt !== undefined && this.now() - this.readAt < this.refreshMs) return { rows: this.rows ?? [], fresh: false };
    return { rows: await this.load(), fresh: true };
  }

  /** Drops the rows: the next `current` reads again. */
  forget(): void {
    this.rows = undefined;
    this.readAt = undefined;
  }

  private load(): Promise<MachineDevice[]> {
    if (this.reading) return this.reading;
    this.readAt = this.now();
    const reading = this.read().then(
      (rows) => (this.rows = rows),
      () => (this.rows ??= []),
    ).finally(() => {
      if (this.reading === reading) this.reading = undefined;
    });
    this.reading = reading;
    return reading;
  }
}
