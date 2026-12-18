import type { DeviceNotice, DeviceReset, E2eDevice } from "@nexus/kit";
import { b64u, fromB64u, generateDeviceKey, noticeDismissMessage, resetCancelMessage, verify } from "@nexus/kit/e2e";
import { describe, expect, it } from "vitest";
import { answersNotice, cancelResetBody, dismissBody, noticeText, phoneSigner, relativeTime, resetText, shownNotices, shownReset } from "./device-notices";

const NOW = Date.parse("2026-12-18T12:00:00Z");
const notice = (deviceId: string, over: Partial<DeviceNotice> = {}): DeviceNotice => ({ deviceId, name: "Ada's laptop", country: "PT", createdAt: NOW - 2 * 3_600_000, state: "trusted", ...over });
const reset = (over: Partial<DeviceReset> = {}): DeviceReset => ({
  id: "drs_1", tenantId: "ten_1", personId: "usr_ada", startedBy: "usr_admin", state: "waiting",
  createdAt: NOW, readyAt: Date.parse("2026-12-19T15:30:00"), expiresAt: NOW + 7 * 86_400_000, closedAt: null, closedBy: null, deviceId: null, ...over,
});
const phone = (over: Partial<E2eDevice> = {}): E2eDevice => ({
  id: "dev_phone", name: "iPhone", encryptionKey: "", signingKey: "", state: "trusted", approvedBy: null, approvalSignature: null,
  createdAt: "2026-11-01T00:00:00Z", approvedAt: null, revokedAt: null, ...over,
});

describe("device notices", () => {
  it("hides the notice for this phone's own device", () => {
    expect(shownNotices([notice("dev_phone"), notice("dev_new")], "dev_phone").map((n) => n.deviceId)).toEqual(["dev_new"]);
    expect(shownNotices([notice("dev_new")], undefined)).toHaveLength(1);
  });

  it("says the device's name, country and when", () => {
    expect(noticeText(notice("dev_new"), NOW)).toBe("New device: Ada's laptop, Portugal, 2 hours ago");
    expect(noticeText(notice("dev_new", { country: null, createdAt: NOW }), NOW)).toBe("New device: Ada's laptop, just now");
  });

  it("says relative times in words", () => {
    expect(relativeTime(NOW - 60_000, NOW)).toBe("1 minute ago");
    expect(relativeTime(NOW - 3 * 86_400_000, NOW)).toBe("3 days ago");
    expect(relativeTime(NOW - 40 * 86_400_000, NOW)).toBe("Nov 8");
  });

  it("shows a waiting reset only, with when it is ready", () => {
    expect(shownReset(reset())?.id).toBe("drs_1");
    for (const state of ["canceled", "claimed", "expired", "a_later_state"]) expect(shownReset(reset({ state }))).toBeUndefined();
    expect(shownReset(null)).toBeUndefined();
    expect(resetText(reset())).toBe("An admin started a reset of your devices. It is ready at Dec 19, 3:30 PM. Not you? Cancel it.");
  });

  it("signs only as a trusted phone with a key, and answers only a newer device's notice", async () => {
    const holder = await generateDeviceKey();
    expect(phoneSigner(phone(), undefined)).toBeUndefined();
    expect(phoneSigner(undefined, holder)).toBeUndefined();
    expect(phoneSigner(phone({ state: "pending" }), holder)).toBeUndefined();
    const signer = phoneSigner(phone(), holder);
    expect(answersNotice(signer, notice("dev_new"))).toBe(true);
    expect(answersNotice(signer, notice("dev_old", { createdAt: Date.parse("2026-10-01T00:00:00Z") }))).toBe(false);
    expect(answersNotice(undefined, notice("dev_new"))).toBe(false);
  });

  it("signs It was me and Cancel reset with this phone's key", async () => {
    const holder = await generateDeviceKey();
    const signer = phoneSigner(phone(), holder)!;
    const dismissed = await dismissBody(signer, "dev_new");
    expect(dismissed.dismisserDeviceId).toBe("dev_phone");
    expect(await verify(holder.signingKey, noticeDismissMessage("dev_new"), fromB64u(dismissed.signature)!)).toBe(true);
    const canceled = await cancelResetBody(signer, "drs_1");
    expect(canceled).toMatchObject({ resetId: "drs_1", deviceId: "dev_phone" });
    expect(await verify(holder.signingKey, resetCancelMessage("drs_1"), fromB64u(canceled.signature)!)).toBe(true);
    expect(canceled.signature).not.toContain("=");
    expect(b64u(fromB64u(canceled.signature)!)).toBe(canceled.signature);
  });
});
