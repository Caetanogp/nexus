import { CoreError, type E2eDevice, type PutThreadKeysRequest, type SyncedEvent, type SyncedThread, type ThreadKey } from "@nexus/kit";
import { confirmDeviceApprover, memoryDeviceTrust, trustedDevices } from "@nexus/kit/device-trust";
import { approvalMessage, b64u, type DeviceKey, formatRecoveryCode, generateDeviceKey, generateRecoveryCode, lockContentKey, sealEvent, sign } from "@nexus/kit/e2e";
import { deviceFingerprint, webCryptoSigner } from "@nexus/kit/pairing";
import { recoveryCodeHolder } from "@nexus/kit/recovery";
import { describe, expect, it } from "vitest";
import { CONFIRM_FIRST, RECOVERY_BATCH, recoveredText, recoverHistory } from "./recovery-unlock";

const PERSON = "user_ada";
const AT = "2026-11-01T00:00:00Z";

async function row(id: string, key: DeviceKey, approver?: { id: string; key: DeviceKey }, state: E2eDevice["state"] = "trusted"): Promise<E2eDevice> {
  const signature = approver && (await sign(approver.key, approvalMessage(id, key.encryptionKey, key.signingKey)));
  return {
    id, name: id, kind: "device", state, encryptionKey: b64u(key.encryptionKey), signingKey: b64u(key.signingKey),
    approvedBy: approver?.id ?? null, approvalSignature: signature ? b64u(signature) : null,
    createdAt: AT, approvedAt: approver ? AT : null, revokedAt: state === "revoked" ? "2026-11-02T00:00:00Z" : null,
  };
}

const id = (n: number) => `0192f3a4-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;
const [T1, T2, T3] = [id(1), id(2), id(3)];
const raw = () => globalThis.crypto.getRandomValues(new Uint8Array(32));

/**
 * Computer A (the root) approved computer B, this phone and the recovery code. `threads`: each locked session's newest
 * key version, and the copies the code holds, by version and signer.
 */
async function setup({ confirm = true } = {}) {
  const [a, b, p] = await Promise.all([generateDeviceKey(), generateDeviceKey(), generateDeviceKey()]);
  const code = formatRecoveryCode(generateRecoveryCode());
  const holder = await recoveryCodeHolder(code, PERSON);
  const approval = await webCryptoSigner(a).signHolderApproval("dev_code", "recovery_code", holder.encryptionKey);
  const rowA = await row("dev_a", a);
  const devices: E2eDevice[] = [
    rowA, await row("dev_b", b, { id: "dev_a", key: a }), await row("dev_p", p, { id: "dev_a", key: a }),
    { ...rowA, id: "dev_code", name: "Recovery code", kind: "recovery_code", encryptionKey: b64u(holder.encryptionKey), signingKey: null,
      approvedBy: "dev_a", approvalSignature: b64u(approval) },
  ];
  const store = memoryDeviceTrust();
  const self = { deviceId: "dev_p", ...p, holder: p };
  if (confirm) await confirmDeviceApprover(devices, self, (await deviceFingerprint(rowA)).code, store);
  const signers = { dev_a: webCryptoSigner(a), dev_b: webCryptoSigner(b) };

  const threads: SyncedThread[] = [];
  const events = new Map<string, SyncedEvent>();
  const codeCopies: ThreadKey[] = [];
  const phoneCopies: ThreadKey[] = [];
  const log: string[] = [];
  const puts: (PutThreadKeysRequest & { threadId: string })[] = [];

  /** A session whose newest event is sealed at `keyVersion` (with `sealedWith`, another key), and the code's copies. */
  const session = async (threadId: string, keyVersion: number, copies: { version: number; by?: "dev_a" | "dev_b" }[], { sealedWith, event = true } = { event: true } as { sealedWith?: Uint8Array; event?: boolean }) => {
    const keys = new Map<number, Uint8Array>();
    for (let version = 1; version <= keyVersion; version++) keys.set(version, raw());
    threads.push({ threadId, personId: PERSON, keyVersion, lastSeq: 0 } as SyncedThread);
    if (event) {
      const plaintext = new TextEncoder().encode(JSON.stringify({ version: 1, at: 1, thread: { local_id: "l", title: threadId, project_name: "p", project_path: "/p" }, event_json: JSON.stringify({ kind: "message" }) }));
      const sealed = await sealEvent(sealedWith ?? keys.get(keyVersion)!, keyVersion - 1, threadId, 0, plaintext);
      events.set(threadId, { seq: 0, at: 1, agent: "claude", keyVersion, sealed: b64u(sealed) });
    }
    for (const { version, by = "dev_a" } of copies) {
      const locked = await lockContentKey(keys.get(version)!, threadId, version - 1, "dev_code", holder.encryptionKey);
      codeCopies.push({ threadId, keyVersion: version, deviceId: "dev_code", lockedKey: b64u(locked), senderDeviceId: by,
        signature: b64u(await signers[by].signThreadKey(threadId, version - 1, "dev_code", locked)), createdAt: AT });
    }
  };

  const core = {
    syncedThreads: async () => ({ threads, nextBefore: null }),
    deviceThreadKeys: async (id: string, { after, limit = 500 }: { after?: string; limit?: number } = {}) => {
      const all = id === "dev_code" ? codeCopies : phoneCopies;
      const start = Number(after ?? 0);
      if (id === "dev_code") log.push(`page ${limit}`);
      const end = start + limit;
      return { keys: all.slice(start, end), nextAfter: end < all.length ? String(end) : null };
    },
    putThreadKeys: async (threadId: string, body: PutThreadKeysRequest) => {
      log.push("put");
      puts.push({ threadId, ...body });
      for (const copy of body.keys) phoneCopies.push({ threadId, keyVersion: body.keyVersion, deviceId: copy.deviceId, lockedKey: copy.lockedKey, senderDeviceId: body.senderDeviceId, signature: copy.signature, createdAt: AT });
      return { threadId, keyVersion: body.keyVersion, stored: ["dev_p"], alreadyPresent: [] };
    },
    threadKey: async (threadId: string, device: string, version?: number) => {
      const found = phoneCopies.find((copy) => copy.threadId === threadId && copy.deviceId === device && copy.keyVersion === version);
      if (!found) throw new CoreError(404, "no copy", "not_found");
      return found;
    },
    syncedEvents: async (threadId: string) => ({ threadId, lastSeq: 0, events: events.has(threadId) ? [events.get(threadId)!] : [] }),
  };
  const ready = { kind: "ready" as const, reader: { deviceId: "dev_p", holder: p }, devices };
  const recover = () => recoverHistory(core as unknown as Parameters<typeof recoverHistory>[0], ready, PERSON, code, store);
  return { session, recover, puts, log, devices, store, self };
}

describe("Recover history", () => {
  it("refuses while this phone's approver is not confirmed, even when called directly", async () => {
    const { session, recover, puts, log } = await setup({ confirm: false });
    await session(T1, 1, [{ version: 1 }]);
    await expect(recover()).rejects.toThrow(CONFIRM_FIRST);
    expect(puts).toEqual([]);
    expect(log).toEqual([]);
  });

  it("stores the version the latest event needs, and counts it once its title opens", async () => {
    const { session, recover, puts } = await setup();
    await session(T1, 2, [{ version: 1 }, { version: 2 }]);
    const done = await recover();
    expect(puts.map((put) => [put.threadId, put.keyVersion, put.senderDeviceId, put.keys[0]!.deviceId])).toEqual([[T1, 2, "dev_p", "dev_p"]]);
    expect(done).toEqual({ unlocked: 1, locked: 1, opened: [T1] });
    expect(recoveredText(done)).toBe("Unlocked 1 of 1");
  });

  it("honours a revocation this phone remembers, though Gateway lists the device as trusted again", async () => {
    const { session, recover, puts, devices, store, self } = await setup();
    await trustedDevices(devices.map((device) => device.id === "dev_b" ? { ...device, state: "revoked", revokedAt: "2026-10-01T00:00:00Z" } : device), self, store);
    await session(T1, 1, [{ version: 1, by: "dev_b" }]);
    await session(T2, 1, [{ version: 1, by: "dev_a" }]);
    const done = await recover();
    expect(puts.map((put) => put.threadId)).toEqual([T2]);
    expect(recoveredText(done)).toBe("Unlocked 1 of 2");
  });

  it("reports only the sessions that now open: N of M", async () => {
    const { session, recover, puts } = await setup();
    await session(T1, 1, [{ version: 1 }]);
    await session(T2, 1, [{ version: 1 }], { sealedWith: raw() });
    await session(T3, 2, [{ version: 1 }]);
    const done = await recover();
    expect(puts.map((put) => put.threadId)).toEqual([T1, T2]);
    expect(done.opened).toEqual([T1]);
    expect(recoveredText(done)).toBe("Unlocked 1 of 3");
  });

  it("opens and writes at most 100 copies before reading the next page", async () => {
    const { session, recover, log } = await setup();
    for (let n = 0; n < RECOVERY_BATCH + 1; n++) await session(id(n + 10), 1, [{ version: 1 }], { event: false });
    const done = await recover();
    expect(RECOVERY_BATCH).toBeLessThanOrEqual(100);
    const runs = log.join(" ").split(/page \d+/).map((run) => run.trim().split(" ").filter(Boolean).length);
    expect(log.filter((entry) => entry.startsWith("page"))).toEqual([`page ${RECOVERY_BATCH}`, `page ${RECOVERY_BATCH}`]);
    expect(runs).toEqual([0, RECOVERY_BATCH, 1]);
    expect(done).toMatchObject({ unlocked: 0, locked: RECOVERY_BATCH + 1 });
  }, 30_000);
});
