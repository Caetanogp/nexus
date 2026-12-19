/**
 * Device link v1's bytes and words, apart from Noise itself (`noise.ts`): the prologue, the Ed25519 `auth` text over
 * the handshake hash, Gateway's link proof, the chunked JSON framing of a transport message, and the messages. Pure
 * functions with no I/O, so the computer's implementation can be checked against them.
 */
import { MAX_NOISE_PLAINTEXT } from "./noise";

/** The largest JSON object on the link, reassembled from its chunks. */
export const MAX_LINK_OBJECT = 16 * 1024 * 1024;
/** One chunk's JSON bytes: a transport message's plaintext less its flag byte. */
export const MAX_LINK_CHUNK = MAX_NOISE_PLAINTEXT - 1;
const LAST = 0x00;
const MORE = 0x01;

const utf8 = (text: string) => new TextEncoder().encode(text);

/** Standard base64 with padding, as the link's `sig` and Gateway's proof header are written. */
export function base64(bytes: Uint8Array): string {
  const alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  let out = "";
  for (let i = 0; i < bytes.length; i += 3) {
    const n = (bytes[i]! << 16) | ((bytes[i + 1] ?? 0) << 8) | (bytes[i + 2] ?? 0);
    out += alphabet[(n >>> 18) & 63]! + alphabet[(n >>> 12) & 63]!;
    out += i + 1 < bytes.length ? alphabet[(n >>> 6) & 63]! : "=";
    out += i + 2 < bytes.length ? alphabet[n & 63]! : "=";
  }
  return out;
}

/** The bytes of standard base64 with padding (unpadded is read too), or `undefined` for any other text. */
export function fromBase64(text: string): Uint8Array | undefined {
  const alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  // Count the trailing `=` by index, stopping at three: a regex here is slow on a long run of `=`.
  let end = text.length;
  while (end > 0 && text.length - end < 3 && text.charCodeAt(end - 1) === 61) end--;
  const body = text.slice(0, end);
  if (text.length - body.length > 2 || body.length % 4 === 1) return undefined;
  const out = new Uint8Array(Math.floor((body.length * 3) / 4));
  let bits = 0;
  let value = 0;
  let at = 0;
  for (const char of body) {
    const digit = alphabet.indexOf(char);
    if (digit < 0) return undefined;
    value = (value << 6) | digit;
    bits += 6;
    if (bits >= 8) {
      bits -= 8;
      out[at++] = (value >>> bits) & 255;
    }
  }
  return out;
}

/**
 * The scheme and host a client reaches Gateway at, as the link's prologue and Gateway's proof bind it: lower case,
 * without a path, and without the scheme's default port (as a browser's `URL.origin`). React Native's `URL` has no
 * `origin`, so this reads the text itself.
 */
export function gatewayOrigin(base: string): string {
  const match = /^([a-z][a-z0-9+.-]*):\/\/(?:[^@/?#]*@)?([^/?#]+)/i.exec(base.trim());
  if (!match) throw new Error("Gateway's address is not a URL.");
  const scheme = match[1]!.toLowerCase();
  let host = match[2]!.toLowerCase();
  if ((scheme === "https" && host.endsWith(":443")) || (scheme === "http" && host.endsWith(":80"))) host = host.slice(0, host.lastIndexOf(":"));
  return `${scheme}://${host}`;
}

/** Who the link joins: Gateway's origin, the person's tenant and id, and the computer. */
export interface LinkScope {
  gatewayOrigin: string;
  tenantId: string;
  personId: string;
  computerId: string;
}

/** The Noise prologue: both sides must agree on every field, or the handshake fails. */
export function linkPrologue(scope: LinkScope): Uint8Array {
  return utf8(["nexus-link-v1", scope.gatewayOrigin, scope.tenantId, scope.personId, scope.computerId].join("\n"));
}

export type LinkRole = "phone" | "computer";

/** What each side signs after the handshake: the label and its role, then the 32 bytes of the handshake hash. */
export function linkAuthMessage(role: LinkRole, handshakeHash: Uint8Array): Uint8Array {
  const label = utf8(`nexus-link-auth-v1\n${role}\n`);
  const out = new Uint8Array(label.length + handshakeHash.length);
  out.set(label);
  out.set(handshakeHash, label.length);
  return out;
}

/** The text a device signs to open a WebSocket leg on Gateway (`host` for the computer, `connect` for the phone). */
export function linkGatewayProofMessage(input: { role: "host" | "connect"; gatewayOrigin: string; computerId: string; deviceId: string; issuedAt: string }): string {
  return ["nexus-link-gateway-v1", input.role, input.gatewayOrigin, input.computerId, input.deviceId, input.issuedAt].join("\n");
}

/** RFC 3339 in UTC, to the second, as Gateway reads `x-nexus-link-issued-at`. */
export function rfc3339(ms: number): string {
  return new Date(Math.floor(ms / 1000) * 1000).toISOString().replace(".000Z", "Z");
}

/** Splits one JSON object into transport plaintexts: a flag byte (`0x01` more follows, `0x00` last), then a chunk. */
export function frameObject(value: object): Uint8Array[] {
  const bytes = utf8(JSON.stringify(value));
  if (bytes.length > MAX_LINK_OBJECT) throw new Error("This message is too large for the link.");
  const frames: Uint8Array[] = [];
  for (let at = 0; at === 0 || at < bytes.length; at += MAX_LINK_CHUNK) {
    const chunk = bytes.subarray(at, at + MAX_LINK_CHUNK);
    const frame = new Uint8Array(chunk.length + 1);
    frame[0] = at + MAX_LINK_CHUNK < bytes.length ? MORE : LAST;
    frame.set(chunk, 1);
    frames.push(frame);
    if (bytes.length === 0) break;
  }
  return frames;
}

/** Joins transport plaintexts back into JSON objects. Throws on a bad flag, an object past the limit, or bad JSON. */
export class FrameReader {
  private parts: Uint8Array[] = [];
  private size = 0;

  /** The whole object once its last chunk came; `undefined` while more follow. */
  push(plaintext: Uint8Array): Record<string, unknown> | undefined {
    const flag = plaintext[0];
    if (flag !== LAST && flag !== MORE) throw new Error("A link message has an unknown flag.");
    this.size += plaintext.length - 1;
    if (this.size > MAX_LINK_OBJECT) throw new Error("A link message is too large.");
    this.parts.push(plaintext.subarray(1));
    if (flag === MORE) return undefined;
    const whole = new Uint8Array(this.size);
    let at = 0;
    for (const part of this.parts) {
      whole.set(part, at);
      at += part.length;
    }
    this.parts = [];
    this.size = 0;
    const value = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(whole)) as unknown;
    if (!value || typeof value !== "object" || Array.isArray(value)) throw new Error("A link message is not a JSON object.");
    return value as Record<string, unknown>;
  }
}

// The messages (section 5). Unknown fields are kept out of these types and ignored; an unknown `type` is ignored.

export interface LinkHello {
  type: "hello";
  name: string;
  generation: number;
  capabilities: string[];
  /** The computer's direct addresses on its private networks, `ws://…/v1/link`. */
  direct: string[];
  /**
   * Section 10.9: the same addresses over TLS (`wss://…/v1/link`), and the pin of the computer's self-signed
   * certificate. Android dials only these. Absent when the computer sent none, or sent one this phone can't use.
   */
  directTls?: LinkDirectTls;
  /** The computer's clock, RFC 3339, when it sent the hello. */
  serverTime?: string;
  /** Section 10: the features the computer offers (`resume`). */
  features: string[];
  /** The link session's id (base64url), when the computer offers `resume`. */
  session?: string;
  /** Whether the computer resumed the session the phone asked for. */
  resumed?: boolean;
  /** On a resume: the highest message number the computer processed from the phone. */
  n?: number;
}

/**
 * The direct path over TLS (section 10.9). `cert`: base64url (no padding) of the SHA-256 of the computer's certificate
 * (DER); the phone's TLS accepts exactly that leaf and ignores names, dates and the chain. `urls`: private `wss://`
 * addresses, in the order `direct` gives them.
 */
export interface LinkDirectTls {
  cert: string;
  urls: string[];
}

/** Section 10's feature: link sessions that survive a dropped connection. */
export const RESUME = "resume";

/**
 * What kind of controller sends `auth` (its optional `client` field). A browser says `browser`, so the computer can
 * apply the organization's "Open sessions in a browser" switch to it. A phone may leave it out.
 */
export type LinkClient = "browser" | "phone";

/**
 * Why the computer closes a link on purpose (`bye`), and the close codes that stand for them when no `bye` came.
 * The phone trusts `bye` over a close code: the relay could forge a code, not a `bye` inside the link.
 */
export type ByeReason =
  | "replaced"
  | "revoked"
  | "remote_control_off"
  | "policy"
  | "computer_sleeping"
  | "shutting_down"
  | "signed_out"
  | "not_allowed";
export const CLOSE_CODES: Record<number, ByeReason | "protocol"> = {
  4000: "protocol",
  4001: "replaced",
  4002: "revoked",
  4003: "remote_control_off",
  4004: "policy",
  4005: "computer_sleeping",
  4006: "shutting_down",
  4007: "not_allowed",
};
/** The relay's own close codes. */
export const RELAY_CLOSE_CODES: Record<number, "host_replaced" | "access_ended" | "gateway_restart" | "host_timeout"> = {
  1000: "host_replaced",
  1008: "access_ended",
  1012: "gateway_restart",
  1013: "host_timeout",
};

/** Messages that carry no number (section 10.2). */
export const UNNUMBERED = new Set(["auth", "hello", "ping", "pong", "ack", "bye"]);

export type CommandState = "claimed" | "completed" | "rejected";

export interface LinkControl {
  threadId: string;
  enabled: boolean;
  reason?: string;
}

/** A session's summary as the computer sends it when it changes: its known fields, and whatever else it sent. */
export interface LinkThreadSummary {
  threadId: string;
  title?: string;
  status?: string;
  lastSeq?: number;
  [field: string]: unknown;
}

const text = (value: unknown, max = 4096): string | undefined => (typeof value === "string" && value.length <= max ? value : undefined);

/** A direct address the phone may dial: `ws://` on a private network, path `/v1/link`. Anything else is dropped. */
export function directUrl(value: unknown): string | undefined {
  return privateLinkUrl(value, "ws");
}

/** A direct address over TLS (section 10.9): `wss://` on a private network, path `/v1/link`. Anything else is dropped. */
export function directTlsUrl(value: unknown): string | undefined {
  return privateLinkUrl(value, "wss");
}

/** An IP literal on a private network with a port and the path `/v1/link`, in the one scheme given. */
function privateLinkUrl(value: unknown, scheme: "ws" | "wss"): string | undefined {
  const url = text(value, 512);
  if (!url) return undefined;
  const match = /^(wss?):\/\/(\[[0-9a-z:.%]+\]|[0-9.]+):(\d{1,5})\/v1\/link$/i.exec(url);
  if (!match || match[1]!.toLowerCase() !== scheme) return undefined;
  const port = Number(match[3]);
  if (port < 1 || port > 65_535) return undefined;
  return privateHost(match[2]!) ? url : undefined;
}

/**
 * A certificate pin as section 10.9 writes it: base64url of a SHA-256 digest, no padding. 32 bytes are 43 characters,
 * and the last one carries 2 unused bits, which a canonical encoding leaves at zero.
 */
export function certPin(value: unknown): string | undefined {
  return typeof value === "string" && /^[A-Za-z0-9_-]{42}[AEIMQUYcgkosw048]$/.test(value) ? value : undefined;
}

/** `hello.directTls`, or `undefined` when it is missing or malformed (a bad pin, no usable address): the relay then. */
function readDirectTls(value: unknown): LinkDirectTls | undefined {
  if (!value || typeof value !== "object" || Array.isArray(value)) return undefined;
  const { cert, urls } = value as { cert?: unknown; urls?: unknown };
  const pin = certPin(cert);
  if (!pin || !Array.isArray(urls)) return undefined;
  const valid = urls.map(directTlsUrl).filter((entry): entry is string => !!entry).slice(0, 16);
  return valid.length ? { cert: pin, urls: valid } : undefined;
}

/** RFC 1918, 100.64.0.0/10 (Tailscale, CGNAT), IPv6 ULA (fc00::/7) and link-local (fe80::/10). */
function privateHost(host: string): boolean {
  if (host.startsWith("[")) {
    const address = host.slice(1, -1).toLowerCase();
    return /^f[cd][0-9a-f]{0,2}:/.test(address) || /^fe[89ab][0-9a-f]?:/.test(address);
  }
  const parts = host.split(".").map(Number);
  if (parts.length !== 4 || parts.some((part) => !Number.isInteger(part) || part < 0 || part > 255)) return false;
  const [a, b] = parts as [number, number, number, number];
  return a === 10 || (a === 172 && b >= 16 && b <= 31) || (a === 192 && b === 168) || (a === 100 && b >= 64 && b <= 127);
}

export function readHello(value: Record<string, unknown>): LinkHello {
  const capabilities = Array.isArray(value.capabilities) ? value.capabilities.map((entry) => text(entry, 64)).filter((entry): entry is string => !!entry).slice(0, 64) : [];
  const direct = Array.isArray(value.direct) ? value.direct.map(directUrl).filter((entry): entry is string => !!entry).slice(0, 16) : [];
  const directTls = readDirectTls(value.directTls);
  const generation = typeof value.generation === "number" && Number.isSafeInteger(value.generation) ? value.generation : 0;
  const serverTime = text(value.serverTime, 64);
  const features = Array.isArray(value.features) ? value.features.map((entry) => text(entry, 64)).filter((entry): entry is string => !!entry).slice(0, 64) : [];
  const session = text(value.session, 64);
  const n = typeof value.n === "number" && Number.isSafeInteger(value.n) && value.n >= 0 ? value.n : undefined;
  return {
    type: "hello", name: text(value.name, 160) ?? "", generation, capabilities, direct, ...(directTls ? { directTls } : {}), ...(serverTime ? { serverTime } : {}), features,
    ...(session ? { session } : {}), ...(typeof value.resumed === "boolean" ? { resumed: value.resumed } : {}), ...(n !== undefined ? { n } : {}),
  };
}

export function readControl(value: Record<string, unknown>): LinkControl | undefined {
  const threadId = text(value.threadId, 128);
  if (!threadId || typeof value.enabled !== "boolean") return undefined;
  const reason = text(value.reason, 2048);
  return { threadId, enabled: value.enabled, ...(reason ? { reason } : {}) };
}

export function readThreadSummary(value: Record<string, unknown>): LinkThreadSummary | undefined {
  const threadId = text(value.threadId, 128);
  if (!threadId) return undefined;
  const { type: _type, ...rest } = value;
  const summary: LinkThreadSummary = { ...rest, threadId };
  if (summary.title !== undefined && typeof summary.title !== "string") delete summary.title;
  if (summary.status !== undefined && typeof summary.status !== "string") delete summary.status;
  if (summary.lastSeq !== undefined && !(typeof summary.lastSeq === "number" && Number.isSafeInteger(summary.lastSeq))) delete summary.lastSeq;
  return summary;
}

/** An event of an `events` message: an object with a whole `seq`. Anything else is dropped. */
export function readLinkEvents(value: unknown): Array<Record<string, unknown> & { seq: number }> {
  if (!Array.isArray(value)) return [];
  return value.filter((event): event is Record<string, unknown> & { seq: number } =>
    !!event && typeof event === "object" && !Array.isArray(event) && typeof (event as { seq?: unknown }).seq === "number" && Number.isSafeInteger((event as { seq: number }).seq));
}

export function readCommandState(value: unknown): CommandState | undefined {
  return value === "claimed" || value === "completed" || value === "rejected" ? value : undefined;
}
