/**
 * Pushes on the phone: what a push carries, and where a tap on it lands. A push holds ids and fixed text only
 * (Gateway's `NotificationPayload`: `kind`, `eventId`, `title`, `path`); a cloud session's names its machine and thread,
 * and a computer's session names its computer and session. No React Native, so vitest runs it.
 */
import type { NotificationItem, PhonePushSettings } from "@nexus/kit";
import { itemTarget, type Target } from "./inbox";

/**
 * Whether Gateway can push to this phone: it holds credentials for its platform (`os`: `Platform.OS`). Until then the
 * app asks for no notification permission (App Review 5.6) and shows no phone push settings.
 */
export function pushesHere(settings: PhonePushSettings, os: string): boolean {
  return os === "ios" ? settings.available.ios : os === "android" ? settings.available.android : false;
}

export interface PushData {
  kind?: string;
  /** The inbox item's id (`ntf_…`). */
  eventId?: string;
  path?: string;
  machineId?: string;
  threadId?: string;
  /** The person's computer that runs the session. */
  computerId?: string;
  /** The session's id on that computer. */
  sessionId?: string;
}

const KEYS = ["kind", "eventId", "path", "machineId", "threadId", "computerId", "sessionId"] as const;

/**
 * The push's data, from wherever the platform put it: Android's data message, or iOS's payload, whose custom keys sit
 * at its top or under `data`. Text fields only.
 */
export function pushData(...sources: unknown[]): PushData {
  const found: PushData = {};
  const read = (value: unknown) => {
    if (!value || typeof value !== "object") return;
    const object = value as Record<string, unknown>;
    for (const key of KEYS) if (typeof object[key] === "string" && object[key] && !found[key]) found[key] = object[key] as string;
    if (object.data && typeof object.data === "object") read(object.data);
  };
  for (const source of sources) read(source);
  return found;
}

/** A cloud session a path names: `…/sessions/cm_…/t_…` or `…/cloud/machines/cm_…/…/t_…`. */
const SESSION_PATH = /\/(?:sessions|cloud\/machines)\/(cm_[\w-]+)\/(?:[\w-]+\/)*?(t_[\w-]+)/;

/**
 * Where a tap on a push goes. `screen`: a screen the push names itself. `item`: the inbox item must be read first, to
 * find its session (`itemLanding`). `inbox`: the push names nothing the phone opens, so the Inbox shows it.
 */
export type Screen = Exclude<Target, { web: string }> | { pathname: "/session/[id]"; params: { id: string; source: "synced" } };
export type PushLanding = { kind: "screen"; target: Screen } | { kind: "item"; eventId: string; pushKind?: string } | { kind: "inbox" } | { kind: "devices" };

/** A push about the person's devices: a new device, or an admin's reset. It opens the device notice (`use-device-notices.ts`). */
const DEVICE_PUSHES = new Set(["devices.new", "devices.reset"]);

export function pushLanding(data: PushData): PushLanding {
  if (data.kind && DEVICE_PUSHES.has(data.kind)) return { kind: "devices" };
  const ask = data.kind === "sessions.needs_you";
  const askParam: Record<string, string> = ask ? { ask: "1" } : {};
  // A computer's session opens where the phone reads it. Its requests show above its composer, so it needs no `ask`.
  if (data.computerId && data.sessionId) {
    return { kind: "screen", target: { pathname: "/session/[id]", params: { id: data.sessionId, source: "synced" } } };
  }
  if (data.machineId && data.threadId) {
    return { kind: "screen", target: { pathname: "/cloud-sessions/[id]", params: { id: data.machineId, thread: data.threadId, ...askParam } } };
  }
  const path = data.path?.match(SESSION_PATH);
  if (path) return { kind: "screen", target: { pathname: "/cloud-sessions/[id]", params: { id: path[1]!, thread: path[2]!, ...askParam } } };
  if (data.eventId) return { kind: "item", eventId: data.eventId, ...(data.kind ? { pushKind: data.kind } : {}) };
  return { kind: "inbox" };
}

/**
 * Whether `target` is the screen in front (`pathname` and its search `params`, as the router says), so a tap on a push
 * for it opens no second copy.
 */
export function onScreen(target: Screen | "/inbox", pathname: string, params: Record<string, string | string[] | undefined>): boolean {
  if (typeof target === "string") return pathname === target;
  const wanted = target.params as Record<string, string | undefined>;
  if (pathname !== target.pathname.replace("[id]", wanted.id ?? "")) return false;
  return wanted.thread === undefined || params.thread === wanted.thread;
}

/** The screen an inbox item opens, read for a push that named only its item; the Inbox when the item is gone. */
export function itemLanding(items: readonly NotificationItem[], eventId: string): Screen | "/inbox" {
  const item = items.find((candidate) => candidate.id === eventId);
  const target = item ? itemTarget(item) : undefined;
  return !target || (typeof target === "object" && "web" in target) ? "/inbox" : target;
}
