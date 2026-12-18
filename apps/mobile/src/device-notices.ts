/**
 * What the phone says about a device the person added and about an admin's reset of their devices
 * (`GET /v1/devices/notices`, `GET /v1/devices/reset`), and what it can do about each. No React Native, so vitest runs it.
 */
import type { DeviceNotice, DeviceReset, E2eDevice } from "@nexus/kit";
import { b64u, noticeDismissMessage, resetCancelMessage, sign, type DeviceKey } from "@nexus/kit/e2e";
import { spokenAgo } from "./ago";

/** The words when this phone cannot sign: the person acts from a device that can. */
export const ACT_ELSEWHERE = "Open Nexus on a trusted computer to keep or remove it.";
export const CANCEL_ELSEWHERE = "Open Nexus on a trusted computer to cancel it.";

/** The notices this phone shows: never the one for its own device. */
export function shownNotices(notices: readonly DeviceNotice[], ownDeviceId: string | undefined): DeviceNotice[] {
  return notices.filter((notice) => notice.deviceId !== ownDeviceId);
}

/** "2 hours ago", "just now", or a date past a month. */
export function relativeTime(at: number, now = Date.now()): string {
  const said = spokenAgo(new Date(at).toISOString(), now);
  return /^\d+ \w+$/.test(said) ? `${said} ago` : said;
}

/** A country's name for its ISO 3166 alpha-2 code, or the code where the platform has no names. */
export function countryName(code: string): string {
  try {
    return new Intl.DisplayNames(["en"], { type: "region" }).of(code) ?? code;
  } catch {
    return code;
  }
}

/** "New device: Ada's laptop, Portugal, 2 hours ago". */
export function noticeText(notice: DeviceNotice, now = Date.now()): string {
  return ["New device: " + notice.name, notice.country ? countryName(notice.country) : undefined, relativeTime(notice.createdAt, now)].filter(Boolean).join(", ");
}

/** The open reset the phone tells the person about: a waiting one only. */
export function shownReset(reset: DeviceReset | null | undefined): DeviceReset | undefined {
  return reset?.state === "waiting" ? reset : undefined;
}

export function resetText(reset: DeviceReset): string {
  const ready = new Date(reset.readyAt).toLocaleString("en-US", { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" });
  return `An admin started a reset of your devices. It is ready at ${ready}. Not you? Cancel it.`;
}

/**
 * This phone as a signer: its trusted device and key, or `undefined` when it holds no key or Gateway does not list
 * its device as trusted.
 */
export type PhoneSigner = { device: E2eDevice; holder: DeviceKey };

export function phoneSigner(self: E2eDevice | undefined, holder: DeviceKey | undefined): PhoneSigner | undefined {
  return self && holder && self.state === "trusted" ? { device: self, holder } : undefined;
}

/** Whether this phone may answer a notice: Gateway takes a dismissal only from a device older than the new one. */
export function answersNotice(signer: PhoneSigner | undefined, notice: DeviceNotice): signer is PhoneSigner {
  return !!signer && Date.parse(signer.device.createdAt) < notice.createdAt;
}

/** The bodies of "It was me" and "Cancel reset", signed by this phone. */
export async function dismissBody(signer: PhoneSigner, deviceId: string) {
  return { dismisserDeviceId: signer.device.id, signature: b64u(await sign(signer.holder, noticeDismissMessage(deviceId))) };
}

export async function cancelResetBody(signer: PhoneSigner, resetId: string) {
  return { resetId, deviceId: signer.device.id, signature: b64u(await sign(signer.holder, resetCancelMessage(resetId))) };
}
