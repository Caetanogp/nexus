/**
 * The host's protocol on a cloud machine's stream (`CoreClient.cloudMachineConnect`), as nexus-host's `src/server.rs`
 * serves it:
 *
 * 1. The client says hello first: `{ "hello": { "token", "protocol" } }`. Gateway checked the person, so the host does
 *    not check a relayed hello's token, and it is empty here. The host answers `{ "hello": { … } }`, or
 *    `{ "error": "…" }` and closes.
 * 2. Then calls `{ "id", "call", "args" }`, each answered `{ "id", "ok" }` or `{ "id", "error" }` in the order they
 *    finish. Pushed events (`{ "event", "payload" }`) come between them.
 *
 * The phone uses the same calls as Desktop to steer sessions, send files, read tasks, open side chats and read Changes.
 */

import { newIdempotencyKey } from "./core-client";
import { base64 } from "./link/protocol";

/** The host protocol this client speaks (nexus-workbench `api::PROTOCOL`). */
export const HOST_PROTOCOL = 1;
/** How long the hello may take, as the desktop waits (nexus-remote `client.rs`). */
export const RELAY_HELLO_MS = 20_000;
/** How long one call may wait for its answer. */
export const RELAY_CALL_MS = 30_000;
// The socket's ready states, as numbers: React Native's WebSocket has no static constants on every version.
const OPEN = 1;
const CLOSED = 3;

/**
 * What the relay needs of a WebSocket: the platform's own (the browser's, React Native's) fits. Handlers take the
 * platform's own event types; the relay reads only a message's `data`.
 */
export interface RelaySocket {
  readonly readyState: number;
  onopen: ((event: never) => void) | null;
  onerror: ((event: never) => void) | null;
  onclose: ((event: never) => void) | null;
  onmessage: ((event: never) => void) | null;
  send(data: string): void;
  close(): void;
}

/** One answer of the host's: its hello's fields. */
export interface RelayHostHello {
  version?: string;
  protocol?: number;
  machine?: string;
  features?: string[];
}

export interface CloudRelay {
  /**
   * One call; rejects with the host's error text, a closed stream or a timeout. A timeout also ends the stream: it may
   * be half open after a network change, with no close coming, so the caller opens a new one.
   */
  call(name: string, args: Record<string, unknown>, timeoutMs?: number): Promise<unknown>;
  /** Whether the stream still takes calls. */
  open(): boolean;
  close(): void;
  /** What the host said it takes, in its hello. */
  readonly features?: readonly string[];
}

export class RelayError extends Error {
  constructor(message: string, readonly kind: "refused" | "closed" | "timeout" | "host" | "unconfirmed") {
    super(message);
    this.name = "RelayError";
  }
}

type Pending = { resolve: (value: unknown) => void; reject: (error: Error) => void; timer: ReturnType<typeof setTimeout> };

/**
 * Says hello on `socket` and resolves once the host answered it. `onEvent` gets each pushed event; `onClose` hears the
 * stream end after the hello (it closed, or a call timed out), so the caller opens a new one for its next call.
 */
export function openCloudRelay(
  socket: RelaySocket,
  options: { onEvent?: (event: string, payload: unknown) => void; onClose?: () => void; helloMs?: number; callMs?: number } = {},
): Promise<CloudRelay> {
  const pending = new Map<number, Pending>();
  let next = 1;
  let ended = false;
  const callMs = options.callMs ?? RELAY_CALL_MS;
  const fail = (error: RelayError) => {
    ended = true;
    for (const [id, call] of pending) {
      clearTimeout(call.timer);
      call.reject(error);
      pending.delete(id);
    }
  };
  // The stream ends on this side: the calls in flight fail, and the caller hears it once.
  const drop = () => {
    if (ended) return;
    fail(new RelayError("The session's machine is not connected.", "closed"));
    if (socket.readyState !== CLOSED) socket.close();
    options.onClose?.();
  };
  const relay: CloudRelay & { features: string[] } = {
    features: [],
    call(name, args, timeoutMs) {
      if (ended || socket.readyState !== OPEN) return Promise.reject(new RelayError("The session's machine is not connected.", "closed"));
      const id = next++;
      return new Promise((resolve, reject) => {
        const timer = setTimeout(() => {
          pending.delete(id);
          reject(new RelayError("The session's machine did not answer in time.", "timeout"));
          drop();
        }, timeoutMs ?? callMs);
        pending.set(id, { resolve, reject, timer });
        try {
          socket.send(JSON.stringify({ id, call: name, args }));
        } catch {
          clearTimeout(timer);
          pending.delete(id);
          reject(new RelayError("The session's machine is not connected.", "closed"));
        }
      });
    },
    open: () => !ended && socket.readyState === OPEN,
    close() {
      fail(new RelayError("The session's machine is not connected.", "closed"));
      if (socket.readyState !== CLOSED) socket.close();
    },
  };

  return new Promise((resolve, reject) => {
    let greeted = false;
    const helloTimer = setTimeout(() => {
      if (greeted) return;
      ended = true;
      reject(new RelayError("The session's machine did not answer in time.", "timeout"));
      socket.close();
    }, options.helloMs ?? RELAY_HELLO_MS);
    const refuse = (error: RelayError) => {
      clearTimeout(helloTimer);
      ended = true;
      reject(error);
    };
    socket.onopen = () => {
      try {
        socket.send(JSON.stringify({ hello: { token: "", protocol: HOST_PROTOCOL } }));
      } catch {
        refuse(new RelayError("Couldn't reach the session's machine.", "closed"));
      }
    };
    socket.onerror = () => {
      if (!greeted) refuse(new RelayError("Couldn't reach the session's machine.", "refused"));
    };
    socket.onclose = () => {
      if (!greeted) refuse(new RelayError("Couldn't reach the session's machine.", "refused"));
      else drop();
    };
    socket.onmessage = (event: never) => {
      const message = parse((event as { data?: unknown }).data);
      if (!message) return;
      if (!greeted) {
        if (typeof message.error === "string") {
          refuse(new RelayError(message.error, "host"));
          socket.close();
          return;
        }
        if (isRecord(message.hello)) {
          const features = message.hello.features;
          if (Array.isArray(features)) relay.features = features.filter((feature): feature is string => typeof feature === "string");
          greeted = true;
          clearTimeout(helloTimer);
          resolve(relay);
        }
        return;
      }
      if (typeof message.event === "string") {
        options.onEvent?.(message.event, message.payload);
        return;
      }
      if (typeof message.id !== "number") return;
      const call = pending.get(message.id);
      if (!call) return;
      pending.delete(message.id);
      clearTimeout(call.timer);
      if (typeof message.error === "string") call.reject(new RelayError(message.error, "host"));
      else call.resolve(message.ok);
    };
  });
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function parse(data: unknown): Record<string, unknown> | undefined {
  if (typeof data !== "string") return undefined;
  try {
    const value = JSON.parse(data) as unknown;
    return isRecord(value) ? value : undefined;
  } catch {
    return undefined;
  }
}

/** An approval's answer, as the phone's Code controls make it (`CodeAction` `approve`). */
export interface RelayApproval {
  requestId: string;
  decision: "allow" | "allowSession" | "deny";
  message: string | null;
  answers: Record<string, string | string[]> | null;
}

/** A host that reserves its machine for a stop says so in its hello (nexus-workbench `lease::RESERVE_FEATURE`). */
export const RESERVE_FEATURE = "reserve";
/** How the host's refusal of a reservation starts (nexus-workbench `lease::BUSY`). The rest is for the person. */
export const RESERVE_BUSY = "busy: ";

/**
 * A sleep reservation's outcome. `held`: work holds the machine, and `why` says what, for the person. `unchecked`: the
 * host is too old to reserve, so nothing was checked.
 */
export type SleepReservation = { kind: "reserved" } | { kind: "held"; why: string } | { kind: "unchecked" };

/**
 * Reserves the machine for a sleep (`host_reserve`): the host refuses while work holds it, and keeps new turns out for
 * two minutes once it grants it. Any other error is passed on.
 */
export async function relayReserveSleep(relay: CloudRelay): Promise<SleepReservation> {
  if (!relay.features?.includes(RESERVE_FEATURE)) return { kind: "unchecked" };
  try {
    await relay.call("host_reserve", { for: "sleep" });
    return { kind: "reserved" };
  } catch (error) {
    if (error instanceof RelayError && error.kind === "host" && error.message.startsWith(RESERVE_BUSY)) {
      return { kind: "held", why: error.message.slice(RESERVE_BUSY.length) };
    }
    throw error;
  }
}

/** The desktop's Send: `wb_send` with the text alone. A message to a busy agent waits for its turn (`queued`). */
export const relaySend = (relay: CloudRelay, threadId: string, text: string, queued = false) =>
  relay.call("wb_send", { threadId, text, images: [], files: [], queued });

// Match nexus-workbench/src/attachments.rs. A 4 MiB piece with base64 and JSON fits the relay's 16 MiB frame.
const MIB = 1024 * 1024;
const CHUNK_BYTES = 4 * MIB;
export const CLOUD_FILE_LIMITS = { count: 10, bytes: 100 * MIB, totalBytes: 200 * MIB };
export const CLOUD_FILE_COUNT_ERROR = `A message takes at most ${CLOUD_FILE_LIMITS.count} files.`;
export const cloudFileTooLarge = (name: string) => `${name} is too large. A file may be at most ${CLOUD_FILE_LIMITS.bytes / MIB} MB.`;

export type RelayFile = {
  name: string;
  mimeType: string;
  /** Raw bytes or standard padded base64, without a data URL prefix. */
  bytes: Uint8Array | string;
};

export function cloudFileProblem(files: readonly { name: string; bytes: number }[]): string | undefined {
  const { count, bytes, totalBytes } = CLOUD_FILE_LIMITS;
  if (files.length > count) return CLOUD_FILE_COUNT_ERROR;
  const big = files.find((file) => file.bytes > bytes);
  if (big) return cloudFileTooLarge(big.name);
  if (files.reduce((total, file) => total + file.bytes, 0) > totalBytes) {
    return `Files may total at most ${totalBytes / MIB} MB.`;
  }
}

function fileSize(bytes: RelayFile["bytes"]): number {
  if (typeof bytes !== "string") return bytes.length;
  const padding = bytes.endsWith("==") ? 2 : bytes.endsWith("=") ? 1 : 0;
  return Math.floor(bytes.length * 3 / 4) - padding;
}

/** Uploads files for this thread before sending the message. The host takes the filename and upload reference. */
export async function relaySendFiles(relay: CloudRelay, threadId: string, text: string, files: readonly RelayFile[], queued = false): Promise<void> {
  const sized = files.map((file) => ({ ...file, size: fileSize(file.bytes) }));
  const problem = cloudFileProblem(sized.map(({ name, size }) => ({ name, bytes: size })));
  if (problem) throw new Error(problem);
  const uploaded: { name: string; upload: string }[] = [];
  try {
    for (const { name, bytes, size } of sized) {
      const uploadId = newIdempotencyKey();
      uploaded.push({ name, upload: uploadId });
      // Align already encoded pieces on base64's three-byte boundary.
      const pieceBytes = typeof bytes === "string" ? CHUNK_BYTES - CHUNK_BYTES % 3 : CHUNK_BYTES;
      let offset = 0;
      do {
        const end = Math.min(offset + pieceBytes, size);
        const data = typeof bytes === "string"
          ? bytes.slice(offset / 3 * 4, Math.ceil(end / 3) * 4)
          : base64(bytes.subarray(offset, end));
        const progress = await relay.call("wb_attachment_chunk", { threadId, uploadId, size, offset, data });
        if (!progress || typeof progress !== "object"
          || !("received" in progress) || progress.received !== end
          || !("done" in progress) || progress.done !== (end === size)) {
          throw new Error("The machine did not confirm the file upload.");
        }
        offset = end;
      } while (offset < size);
    }
    try {
      await relay.call("wb_send_files", { threadId, text, images: [], files: uploaded, queued });
    } catch (error) {
      if (error instanceof RelayError && (error.kind === "closed" || error.kind === "timeout")) {
        throw new RelayError("The files may have been sent. Check the transcript before retrying.", "unconfirmed");
      }
      throw error;
    }
  } catch (error) {
    await Promise.allSettled(uploaded.map(({ upload }) => relay.call("wb_attachment_cancel", { threadId, uploadId: upload })));
    throw error;
  }
}

/** An answer to the agent's request: allow, allow for the session, or deny with what to do instead. */
export const relayApprove = (relay: CloudRelay, threadId: string, approval: RelayApproval) =>
  relay.call("wb_approve", { threadId, requestId: approval.requestId, decision: approval.decision, message: approval.message, answers: approval.answers });

/** The desktop's Stop: the turn ends, and the agent keeps the conversation for the next message. */
export const relayStop = (relay: CloudRelay, threadId: string) => relay.call("wb_interrupt", { threadId });

/** The desktop's Rename: `wb_thread_update` with the title alone, so nothing else of the session changes. */
export const relayRename = (relay: CloudRelay, threadId: string, title: string) =>
  relay.call("wb_thread_update", { threadId, title });

const THREAD_STATUSES = ["idle", "starting", "running", "approval", "interrupted", "error"] as const;

/** The side chat fields of ThreadSummary in crates/nexus-workbench/contract.ts. */
export interface RelaySideChat {
  id: string;
  title: string;
  status: typeof THREAD_STATUSES[number];
  createdAt: number;
  sideChat: true;
  sourceThreadId: string;
}

// Wire fields from nexus-workbench/contract.ts. The reader parses event bodies it knows.
/** The StoredEvent envelope. The transcript reader checks the body of each event it uses. */
export interface RelayThreadEvent {
  threadId: string;
  seq: number;
  at: number;
  event: Record<string, unknown> & { kind: string };
}

export interface RelayTaskOutput {
  output: string;
  totalBytes: number;
  truncated: boolean;
}

type TaskArgs = { threadId: string; taskId: string };

/** The thread's events after `afterSeq`. Each row must belong to `threadId` and name its event's `kind`. */
export async function relayThreadEvents(relay: CloudRelay, args: { threadId: string; afterSeq: number }): Promise<RelayThreadEvent[]> {
  const { threadId } = args;
  const rows = await relay.call("wb_thread_events", args);
  if (!Array.isArray(rows)) throw new RelayError("The host sent invalid thread events.", "host");
  return rows.map((row: unknown) => {
    if (isRecord(row) && row.threadId === threadId && typeof row.seq === "number" && Number.isSafeInteger(row.seq) &&
        typeof row.at === "number" && Number.isFinite(row.at) && isRecord(row.event) && typeof row.event.kind === "string") {
      return { threadId, seq: row.seq, at: row.at, event: { ...row.event, kind: row.event.kind } };
    }
    throw new RelayError("The host sent invalid thread events.", "host");
  });
}

export async function relayTaskOutput(relay: CloudRelay, args: TaskArgs): Promise<RelayTaskOutput> {
  const result = await relay.call("wb_task_output", args);
  if (result && typeof result === "object" &&
    "output" in result && typeof result.output === "string" &&
    "totalBytes" in result && typeof result.totalBytes === "number" && Number.isSafeInteger(result.totalBytes) && result.totalBytes >= 0 &&
    "truncated" in result && typeof result.truncated === "boolean") {
    return { output: result.output, totalBytes: result.totalBytes, truncated: result.truncated };
  }
  throw new RelayError("The host sent invalid task output.", "host");
}

export async function relayTaskStop(relay: CloudRelay, args: TaskArgs): Promise<null> {
  const result = await relay.call("wb_task_stop", args);
  if (result !== null) throw new RelayError("The host sent an invalid task stop response.", "host");
  return result;
}

function readSideChat(value: unknown): RelaySideChat {
  if (isRecord(value)) {
    const { id, sourceThreadId, sideChat, title, createdAt } = value;
    const status = THREAD_STATUSES.find((status) => status === value.status);
    if (typeof id === "string" && id && typeof sourceThreadId === "string" && sourceThreadId &&
        sideChat === true && typeof title === "string" && typeof createdAt === "number" && Number.isFinite(createdAt) && status) {
      return { id, sourceThreadId, sideChat, title, createdAt, status };
    }
  }
  throw new RelayError("The machine sent an invalid side chat.", "host");
}

export async function relaySideChats(relay: CloudRelay): Promise<RelaySideChat[]> {
  const rows = await relay.call("wb_threads", {});
  if (!Array.isArray(rows)) throw new RelayError("The machine sent an invalid side chat list.", "host");
  return rows.filter((row: unknown) => isRecord(row) && row.sideChat === true).map(readSideChat);
}

export async function relayStartSideChat(relay: CloudRelay, threadId: string): Promise<RelaySideChat> {
  return readSideChat(await relay.call("wb_side_chat", { threadId }));
}

/** True when the host deleted an unused chat. False when the host kept it. */
export async function relayCloseSideChat(relay: CloudRelay, threadId: string): Promise<boolean> {
  const deleted = await relay.call("wb_side_chat_close", { threadId });
  if (typeof deleted !== "boolean") throw new RelayError("The machine sent an invalid close response.", "host");
  return deleted;
}

export {
  relayGitState, relayChanges, relayChangedTurns, relayDiff, relayDiffTargets, relayCommit, relayPullRequest,
} from "./cloud-git";
