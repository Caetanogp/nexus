import { newIdempotencyKey, type CoreClient } from "@nexus/kit";
import { openCloudRelay, relayApprove, relayRename, relayReserveSleep, relaySend, relaySendFiles, relayStop, relayTaskOutput, relayTaskStop, relayThreadEvents, type CloudRelay, type RelayApproval, type RelayFile, type RelaySocket, type SleepReservation } from "@nexus/kit/cloud-relay";
import { steerRoute, type CloudRow } from "./cloud-sessions";

type Core = Pick<CoreClient, "sendCloudSessionMessage" | "answerCloudSession" | "stopCloudSession" | "cloudMachine" | "wakeCloudMachine" | "cloudMachineConnect">;
export type SteerTarget = Pick<CloudRow, "sessionId" | "machineId" | "threadId">;

/** How long the phone waits for a woken machine's host: 20 looks, 3 seconds apart. */
export const WAKE_LOOKS = 20;
export const WAKE_EVERY_MS = 3_000;

/**
 * Steers one cloud session from the phone: Send, an approval's answer and Stop (`steerRoute` says which way each
 * goes). The stream to the machine's host opens on the first action and stays open for the next, until `close`. A
 * machine that sleeps is woken first, and the phone waits for its host. No React Native, so vitest runs it.
 */
export class CloudSteer {
  private relay: CloudRelay | undefined;
  private opening: Promise<CloudRelay> | undefined;
  private closed = false;
  /** A message's key, kept while it may not have reached Gateway, so a retry of the same text is the same message. */
  private sendKey: { text: string; key: string } | undefined;

  constructor(
    private readonly core: Core,
    private readonly open: (url: string, headers: Record<string, string>) => RelaySocket,
    private readonly wait: (ms: number) => Promise<void> = (ms) => new Promise((resolve) => setTimeout(resolve, ms)),
  ) {}

  async send(target: SteerTarget, text: string, queued: boolean, files: readonly RelayFile[] = []): Promise<void> {
    if (steerRoute("send", target, files.length > 0) === "gateway") {
      if (this.sendKey?.text !== text) this.sendKey = { text, key: newIdempotencyKey() };
      await this.core.sendCloudSessionMessage(target.sessionId!, { text }, this.sendKey.key);
      this.sendKey = undefined;
      return;
    }
    if (files.length) await this.sendFiles(target, text, files, queued);
    else await relaySend(await this.host(target), thread(target), text, queued);
  }

  async sendFiles(target: SteerTarget, text: string, files: readonly RelayFile[], queued: boolean): Promise<void> {
    await relaySendFiles(await this.host(target), thread(target), text, files, queued);
  }

  async approve(target: SteerTarget, approval: RelayApproval): Promise<void> {
    if (steerRoute("approve", target, approval) === "gateway") {
      const decision = approval.decision === "deny" ? "deny" : "allow";
      await this.core.answerCloudSession(target.sessionId!, { requestId: approval.requestId, decision, message: approval.message });
      return;
    }
    await relayApprove(await this.host(target), thread(target), approval);
  }

  /** Stop interrupts the current turn through the host. The next message continues the session. */
  async stop(target: SteerTarget): Promise<"interrupted" | "unreachable"> {
    let relay: CloudRelay;
    try {
      relay = await this.host(target);
    } catch (error) {
      if (!target.sessionId) throw error;
      return "unreachable";
    }
    await relayStop(relay, thread(target));
    return "interrupted";
  }

  /** Rename through the host, as the desktop does: Gateway has no rename for a cloud session. */
  async rename(target: SteerTarget, title: string): Promise<void> {
    await relayRename(await this.host(target), thread(target), title);
  }

  /** End a session Gateway started after the person confirms. */
  async end(sessionId: string): Promise<"ended"> {
    await this.core.stopCloudSession(sessionId, newIdempotencyKey());
    return "ended";
  }

  async taskEvents(target: SteerTarget, afterSeq: number) {
    return relayThreadEvents(await this.host(target), { threadId: thread(target), afterSeq });
  }

  async taskOutput(target: SteerTarget, taskId: string) {
    return relayTaskOutput(await this.host(target), { threadId: thread(target), taskId });
  }

  async stopTask(target: SteerTarget, taskId: string): Promise<void> {
    await relayTaskStop(await this.host(target), { threadId: thread(target), taskId });
  }

  /** Runs a call on the session's host, waiting for it to wake when needed. */
  async runOnMachine<T>(
    target: SteerTarget,
    run: (relay: CloudRelay, threadId: string) => Promise<T>,
    onWake?: () => void,
  ): Promise<T> {
    const threadId = thread(target);
    return run(await this.host(target, onWake), threadId);
  }

  /**
   * Reserves machine `machineId` for a sleep through its host (`relayReserveSleep`). It never wakes the machine. A host
   * the phone cannot reach now holds no turn it could cut, so the sleep goes ahead unchecked.
   */
  async reserveSleep(machineId: string): Promise<SleepReservation> {
    let relay: CloudRelay;
    try {
      relay = this.relay?.open() ? this.relay : await this.dial(machineId);
    } catch {
      return { kind: "unchecked" };
    }
    return relayReserveSleep(relay);
  }

  /** Closes the stream; the next action opens it again. */
  close(): void {
    this.relay?.close();
    this.relay = undefined;
  }

  /** The screen went: close the stream, and stop waiting for a machine to wake. */
  dispose(): void {
    this.closed = true;
    this.close();
  }

  /** Opens the session's host stream, waking its machine when it sleeps. */
  host(target: SteerTarget, onWake?: () => void): Promise<CloudRelay> {
    if (this.closed) return Promise.reject(new Error("The session's screen closed."));
    if (this.relay?.open()) return Promise.resolve(this.relay);
    this.opening ??= this.connect(target, onWake).finally(() => { this.opening = undefined; });
    return this.opening;
  }

  private async connect(target: SteerTarget, onWake?: () => void): Promise<CloudRelay> {
    const machineId = target.machineId;
    if (!machineId || !target.threadId) throw new Error("This session's machine isn't ready yet. Try again in a moment.");
    try {
      return await this.dial(machineId);
    } catch (first) {
      if (this.closed) throw first;
      const machine = await this.core.cloudMachine(machineId);
      if (this.closed || machine.hostOnline) throw first;
      if (machine.state === "failed" || machine.state === "gone") throw new Error("This session's machine is gone.");
      onWake?.();
      if (machine.state === "sleeping" || machine.state === "stopping") await this.core.wakeCloudMachine(machineId, newIdempotencyKey());
      for (let look = 0; look < WAKE_LOOKS && !this.closed; look++) {
        await this.wait(WAKE_EVERY_MS);
        if (this.closed) break;
        const now = await this.core.cloudMachine(machineId);
        if (this.closed) break;
        if (now.hostOnline) return this.dial(machineId);
        if (now.state === "failed" || now.state === "gone") throw new Error("This session's machine is gone.");
      }
      throw new Error("The session's machine didn't wake in time. Try again.");
    }
  }

  private async dial(machineId: string): Promise<CloudRelay> {
    const relay: CloudRelay = await openCloudRelay(this.core.cloudMachineConnect(machineId, this.open), {
      onClose: () => { if (this.relay === relay) this.relay = undefined; },
    });
    if (this.closed) {
      relay.close();
      throw new Error("The session's screen closed.");
    }
    this.relay = relay;
    return relay;
  }
}

const thread = (target: SteerTarget) => {
  if (!target.threadId) throw new Error("This session's machine isn't ready yet. Try again in a moment.");
  return target.threadId;
};
