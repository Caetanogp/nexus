/**
 * Recover history: the person's recovery code (`@nexus/kit/recovery`) opens its copies of their locked sessions' keys,
 * and this phone stores a copy of each, signed by itself, as a device copies history to itself. It is not the way back
 * (`recoverWith`): this phone stays as it is, and the person's other devices stay trusted.
 */
import type { CoreClient, E2eDevice } from "@nexus/kit";
import { CoreError } from "@nexus/kit";
import { deviceTrustStore, type DeviceTrustStore, trustedDevices } from "@nexus/kit/device-trust";
import { b64u, lockContentKey } from "@nexus/kit/e2e";
import { holderKind, webCryptoSigner } from "@nexus/kit/pairing";
import { findRecoveryKey, RecoveryError, recoveryCodeHolder, unlockPages } from "@nexus/kit/recovery";
import { gatewayKeyCopies, openSyncedEvent, ThreadKeys } from "@nexus/kit/synced-sessions";
import type { ReaderState } from "./code-sessions";

type Ready = Extract<ReaderState, { kind: "ready" }>;
type Core = Pick<CoreClient, "syncedThreads" | "deviceThreadKeys" | "putThreadKeys" | "syncedEvents" | "threadKey">;

/** Copies opened, stored and wiped at a time: one page of the recovery key's copies. */
export const RECOVERY_BATCH = 100;

export const CONFIRM_FIRST = "Confirm this phone's approver to unlock";

/** The person registered a recovery code, and it is trusted. */
export function hasRecoveryCode(devices: readonly E2eDevice[]): boolean {
  return devices.some((device) => holderKind(device) === "recovery_code" && device.state === "trusted");
}

/**
 * Stores this phone's copy of each locked session's key that the recovery code opens: the version the session's latest
 * event needs. `locked`: the person's sessions this phone held no copy of that version for. `unlocked`: those whose
 * latest event now opens on this phone, by the copy read back from Gateway. `opened`: their ids.
 *
 * Refuses unless this phone's own check trusts it and its approver, with the trust it remembers in `store`: the same
 * check that opens a session here, so a signer it saw revoked stays refused.
 */
export async function recoverHistory(core: Core, ready: Ready, personId: string, code: string, store: DeviceTrustStore = deviceTrustStore()) {
  const { reader, devices } = ready;
  const { deviceId, holder } = reader;
  const trust = await trustedDevices(devices, { deviceId, ...holder, holder, ...(reader.trust ? { trust: reader.trust } : {}) }, store).catch(() => undefined);
  const approver = trust?.me.approvedBy;
  if (!trust || (approver && !trust.trusted.has(approver))) throw new Error(CONFIRM_FIRST);

  const codeHolder = await recoveryCodeHolder(code, personId);
  const recoveryKey = findRecoveryKey(devices, codeHolder);
  if (!recoveryKey || holderKind(recoveryKey) !== "recovery_code") throw new RecoveryError("unknown");

  const held = new Set<string>();
  let after: string | undefined;
  do {
    const page = await core.deviceThreadKeys(deviceId, { after, limit: 500 });
    for (const copy of page.keys) held.add(`${copy.threadId}:${copy.keyVersion}`);
    after = page.nextAfter ?? undefined;
  } while (after);
  const wanted = new Map<string, { keyVersion: number; lastSeq: number }>();
  let before: string | undefined;
  do {
    const page = await core.syncedThreads({ before, limit: 100 });
    for (const thread of page.threads) {
      if (thread.personId !== personId || thread.keyVersion === null || thread.lastSeq === null) continue;
      if (!held.has(`${thread.threadId}:${thread.keyVersion}`)) wanted.set(thread.threadId, { keyVersion: thread.keyVersion, lastSeq: thread.lastSeq });
    }
    before = page.nextBefore && page.nextBefore !== before ? page.nextBefore : undefined;
  } while (before);

  const signer = webCryptoSigner(holder);
  const opened: string[] = [];
  const opens = async (threadId: string, lastSeq: number) => {
    try {
      const last = (await core.syncedEvents(threadId, { before: lastSeq + 1, limit: 1 })).events.at(-1);
      if (!last) return false;
      const keys = new ThreadKeys(threadId, reader, devices, gatewayKeyCopies(core, threadId, deviceId), undefined, store);
      return (await openSyncedEvent(keys, last)).state === "open";
    } catch {
      return false;
    }
  };
  const want = ({ threadId, keyVersion }: { threadId: string; keyVersion: number }) => wanted.get(threadId)?.keyVersion === keyVersion;
  for await (const { keys } of unlockPages(core, devices, recoveryKey, codeHolder, trust, { limit: RECOVERY_BATCH, want })) {
    const stored: string[] = [];
    try {
      for (const key of keys) {
        const epoch = key.keyVersion - 1;
        const locked = await lockContentKey(key.raw, key.threadId, epoch, deviceId, signer.encryptionKey);
        key.raw.fill(0);
        const signature = await signer.signThreadKey(key.threadId, epoch, deviceId, locked);
        try {
          await core.putThreadKeys(key.threadId, { keyVersion: key.keyVersion, senderDeviceId: deviceId, keys: [{ deviceId, lockedKey: b64u(locked), signature: b64u(signature) }] });
          stored.push(key.threadId);
        } catch (error) {
          // Deleted since (410), or its copies revoked (409).
          if (!(error instanceof CoreError) || (error.status !== 410 && error.status !== 409)) throw error;
        }
      }
    } finally {
      for (const key of keys) key.raw.fill(0);
    }
    for (const threadId of stored) if (await opens(threadId, wanted.get(threadId)!.lastSeq)) opened.push(threadId);
  }
  return { unlocked: opened.length, locked: wanted.size, opened };
}

/** What the person reads once it ran: how many of their locked sessions opened. */
export function recoveredText({ unlocked, locked }: { unlocked: number; locked: number }): string {
  return locked ? `Unlocked ${unlocked} of ${locked}` : "No locked sessions to unlock";
}
