/**
 * The session server's words for a viewer (`GET /v1/computers/live`): the device proof, and readers for what Gateway
 * sends. The messages copy device link v1 section 5 (`link/protocol.ts`), with a `computerId` on each, since one socket
 * serves every computer of the person. `action` and `request` are the device link's JSON, unchanged. Pure functions.
 */
import { base64, readLinkEvents, rfc3339 } from "./link/protocol";

/** The proof's role: `live` for a viewer, `serve` for a computer, `consent` to record or withdraw a device's consent. */
export type SessionServerRole = "live" | "serve" | "consent";

/**
 * The text a device signs to open a session server socket. A viewer's `computerId` is empty. The label and the role
 * differ from the relay's proof (`linkGatewayProofMessage`), so neither proof opens the other's route.
 */
export function sessionServerProofMessage(input: { role: SessionServerRole; gatewayOrigin: string; computerId?: string; deviceId: string; issuedAt: string }): string {
  return ["nexus-session-server-v1", input.role, input.gatewayOrigin, input.computerId ?? "", input.deviceId, input.issuedAt].join("\n");
}

type ProofInput = { gatewayOrigin: string; deviceId: string; now: number; sign: (message: string) => Promise<Uint8Array> };

/** A device's proof headers for `role`, with no computer. `now` is Gateway's clock (the client's offset applied), in ms. */
export async function sessionServerHeaders(role: Exclude<SessionServerRole, "serve">, input: ProofInput): Promise<Record<string, string>> {
  const issuedAt = rfc3339(input.now);
  const signature = await input.sign(sessionServerProofMessage({ role, gatewayOrigin: input.gatewayOrigin, deviceId: input.deviceId, issuedAt }));
  return { "x-nexus-device-id": input.deviceId, "x-nexus-link-proof": base64(signature), "x-nexus-link-issued-at": issuedAt };
}

/**
 * What this viewer reads from the session server, sent when it opens `live` and when it records consent. Gateway serves
 * an account from the session server only once each of its phones says it can read it.
 */
export const SESSION_SERVER_VIEWER: Readonly<Record<string, string>> = { "x-nexus-viewer": "served-v1" };

/** The viewer's proof headers. */
export function sessionServerLiveHeaders(input: ProofInput): Promise<Record<string, string>> {
  return sessionServerHeaders("live", input);
}

/**
 * One of the person's computers, and whether its `serve` socket is up. `since`: when that last changed (ms). `kind`:
 * absent for a computer; `cloud` for a cloud machine (`cm_…`), online while it runs. Any other word is a newer kind.
 */
export interface ServerComputer {
  computerId: string;
  name: string;
  online: boolean;
  since?: number;
  kind?: string;
}

/** The `kind` of a cloud machine: Gateway runs its sessions, and no device link reaches it. */
export const CLOUD_COMPUTER = "cloud";

/** Whether Gateway names this computer a cloud machine. */
export const isCloudComputer = (computer: Pick<ServerComputer, "kind"> | undefined): boolean => computer?.kind === CLOUD_COMPUTER;

export interface ServerHello {
  /** Gateway's clock when it sent the hello, in ms. */
  serverTime?: number;
  features: string[];
  computers: ServerComputer[];
}

/** A session's summary: its known fields, and whatever else Gateway sent. */
export interface ServerThread {
  computerId: string;
  sessionId: string;
  lastSeq: number;
  title?: string;
  status?: string;
  archived?: boolean;
  updatedAt?: number;
  [field: string]: unknown;
}

/** `GET /v1/computers/sessions`: one page of the person's sessions, newest first. `nextCursor` is null on the last. */
export interface ServerSessionPage {
  sessions: ServerThread[];
  nextCursor: string | null;
}

/** `GET …/sessions/{sessionId}/events`: events in seq order; `more` when older ones exist before a `before` page. */
export interface ServerEventPage {
  events: Array<Record<string, unknown> & { seq: number }>;
  more: boolean;
}

export interface ServerControl {
  computerId: string;
  sessionId: string;
  enabled: boolean;
  reason?: string;
}

/**
 * A command's state on Gateway (the design's state machine): `queued` and `delivered` on Gateway, then the computer's
 * `claimed`, `completed` or `rejected`; `expired` when its deadline passed before delivery.
 */
export type ServerCommandState = "queued" | "delivered" | "claimed" | "completed" | "rejected" | "expired";
export const FINAL_COMMAND_STATES: ReadonlySet<ServerCommandState> = new Set(["completed", "rejected", "expired"]);

export interface ServerError {
  id?: string;
  computerId?: string;
  sessionId?: string;
  code: string;
  message?: string;
}

/** Error codes that change what the viewer does. */
export const WATCH_LAGGED = "watch_lagged";
export const END_TO_END_ORG = "end_to_end_org";
/** Gateway has no record of this device's consent: record it (`PUT /v1/computers/consent`), then try once more. */
export const REMOTE_CONTROL_NOT_ENABLED = "remote_control_not_enabled";
/** No such session: Gateway deleted it with its events, or never had it. A watch and an events read end with it. */
export const SESSION_NOT_FOUND = "session_not_found";
/** Gateway has no session store (no database): the 503 code. */
export const SESSION_SERVER_UNAVAILABLE = "session_server_unavailable";
/**
 * The organization requires approvals, and no trusted device approved this one yet: a 409 code and a `bye` reason.
 * Nothing on the device is wrong or deleted; it serves again once approved.
 */
export const DEVICE_APPROVAL_REQUIRED = "device_approval_required";
/** What to tell the person when Gateway says {@link DEVICE_APPROVAL_REQUIRED}. */
export const DEVICE_APPROVAL_REQUIRED_MESSAGE = "Approve this device from one of your trusted devices.";

const text = (value: unknown, max = 4096): string | undefined => (typeof value === "string" && value.length <= max ? value : undefined);
const whole = (value: unknown): number | undefined => (typeof value === "number" && Number.isSafeInteger(value) ? value : undefined);

/** A time as Gateway writes it: ms, or RFC 3339. */
function timeOf(value: unknown): number | undefined {
  if (typeof value === "number" && Number.isFinite(value)) return value;
  if (typeof value !== "string") return undefined;
  const ms = Date.parse(value);
  return Number.isFinite(ms) ? ms : undefined;
}

/** Gateway's record of this device's Remote control consent (`GET /v1/computers/consent`). */
export interface ServerConsent {
  /** When the person enabled Remote control on this device, in ms; `null` when they have not. */
  acceptedAt: number | null;
  /** The account's organization keeps sessions end to end: the session server does not hold them. */
  endToEnd: boolean;
}

/** `undefined` when the answer is not one: the phone then does not know whether the account is end to end. */
export function readServerConsent(value: unknown): ServerConsent | undefined {
  if (!value || typeof value !== "object" || Array.isArray(value)) return undefined;
  const entry = value as Record<string, unknown>;
  if (typeof entry.endToEnd !== "boolean") return undefined;
  const acceptedAt = entry.acceptedAt === null ? null : timeOf(entry.acceptedAt);
  if (acceptedAt === undefined) return undefined;
  return { acceptedAt, endToEnd: entry.endToEnd };
}

export function readServerComputer(value: unknown): ServerComputer | undefined {
  if (!value || typeof value !== "object" || Array.isArray(value)) return undefined;
  const entry = value as Record<string, unknown>;
  const computerId = text(entry.computerId, 128);
  if (!computerId || typeof entry.online !== "boolean") return undefined;
  const since = timeOf(entry.since);
  const kind = text(entry.kind, 64);
  return { computerId, name: text(entry.name, 160) ?? "", online: entry.online, ...(since !== undefined ? { since } : {}), ...(kind ? { kind } : {}) };
}

export function readServerHello(value: Record<string, unknown>): ServerHello {
  const features = Array.isArray(value.features) ? value.features.map((entry) => text(entry, 64)).filter((entry): entry is string => !!entry).slice(0, 64) : [];
  const computers = Array.isArray(value.computers) ? value.computers.map(readServerComputer).filter((entry): entry is ServerComputer => !!entry).slice(0, 1000) : [];
  const serverTime = timeOf(value.serverTime);
  return { features, computers, ...(serverTime !== undefined ? { serverTime } : {}) };
}

/**
 * A `computer` message: the online state, and the name when it changed. `name` and `kind` are absent when Gateway left
 * them out.
 */
export function readComputerChange(value: Record<string, unknown>): { computerId: string; online: boolean; name?: string; kind?: string } | undefined {
  const computerId = text(value.computerId, 128);
  if (!computerId || typeof value.online !== "boolean") return undefined;
  const name = text(value.name, 160);
  const kind = text(value.kind, 64);
  return { computerId, online: value.online, ...(name !== undefined ? { name } : {}), ...(kind ? { kind } : {}) };
}

export function readServerThread(value: Record<string, unknown>): ServerThread | undefined {
  const computerId = text(value.computerId, 128);
  const sessionId = text(value.sessionId, 128);
  const lastSeq = whole(value.lastSeq);
  if (!computerId || !sessionId || lastSeq === undefined || lastSeq < -1) return undefined;
  const { type: _type, ...rest } = value;
  const thread: ServerThread = { ...rest, computerId, sessionId, lastSeq };
  if (thread.title !== undefined && typeof thread.title !== "string") delete thread.title;
  if (thread.status !== undefined && typeof thread.status !== "string") delete thread.status;
  if (thread.archived !== undefined && typeof thread.archived !== "boolean") delete thread.archived;
  const updatedAt = timeOf(value.updatedAt);
  if (updatedAt !== undefined) thread.updatedAt = updatedAt;
  else delete thread.updatedAt;
  return thread;
}

export function readServerEvents(value: Record<string, unknown>): { computerId: string; sessionId: string; events: Array<Record<string, unknown> & { seq: number }> } | undefined {
  const computerId = text(value.computerId, 128);
  const sessionId = text(value.sessionId, 128);
  if (!computerId || !sessionId) return undefined;
  return { computerId, sessionId, events: readLinkEvents(value.events) };
}

export function readServerControl(value: Record<string, unknown>): ServerControl | undefined {
  const computerId = text(value.computerId, 128);
  const sessionId = text(value.sessionId, 128);
  if (!computerId || !sessionId || typeof value.enabled !== "boolean") return undefined;
  const reason = text(value.reason, 2048);
  return { computerId, sessionId, enabled: value.enabled, ...(reason ? { reason } : {}) };
}

export function readServerCommandState(value: unknown): ServerCommandState | undefined {
  return value === "queued" || value === "delivered" || value === "claimed" || value === "completed" || value === "rejected" || value === "expired" ? value : undefined;
}

export function readServerError(value: Record<string, unknown>): ServerError {
  const id = text(value.id, 128);
  const computerId = text(value.computerId, 128);
  const sessionId = text(value.sessionId, 128);
  const message = text(value.message, 2048);
  return { code: text(value.code, 128) ?? "error", ...(id ? { id } : {}), ...(computerId ? { computerId } : {}), ...(sessionId ? { sessionId } : {}), ...(message ? { message } : {}) };
}

/**
 * Gateway stores an event over 256 KiB as a placeholder under the same seq: `{"kind":"omitted","reason":"too_large",
 * "bytes":N}`. It may come as the event itself, or inside the event's `event`. Returns its size, or `undefined` for any
 * other event.
 */
export function omittedBytes(event: Record<string, unknown>): number | undefined {
  const inner = event.event && typeof event.event === "object" && !Array.isArray(event.event) ? (event.event as Record<string, unknown>) : undefined;
  for (const candidate of [event, inner]) {
    if (candidate?.kind === "omitted" && candidate.reason === "too_large") {
      const bytes = candidate.bytes;
      return typeof bytes === "number" && Number.isFinite(bytes) && bytes >= 0 ? bytes : 0;
    }
  }
  return undefined;
}

/** What the reader shows for a placeholder: a note, never an error. */
export function omittedText(bytes: number): string {
  return `This message was too large to sync (${Math.max(1, Math.ceil(bytes / 1024))} KB)`;
}
