import { expect, it } from "vitest";
import type { DeviceNotice, DeviceReset } from "./api";
import { CoreError, createCoreClient } from "./core-client";

const notice: DeviceNotice = { deviceId: "dev_new000000001", name: "Ada's laptop", country: "PT", createdAt: 1_797_000_000_000, state: "trusted" };

const reset: DeviceReset = {
  id: "drs_1",
  tenantId: "ten_1",
  personId: "usr_ada",
  startedBy: "usr_admin",
  state: "waiting",
  createdAt: 1_797_000_000_000,
  readyAt: 1_797_086_400_000,
  expiresAt: 1_797_691_200_000,
  closedAt: null,
  closedBy: null,
  deviceId: null,
};

type Seen = { method: string; url: string; body?: unknown };

function client(seen: Seen[], status: number, body?: unknown) {
  return createCoreClient({
    baseUrl: "http://gateway.invalid",
    fetch: async (url, init) => {
      seen.push({ method: init?.method ?? "GET", url: String(url), ...(init?.body ? { body: JSON.parse(String(init.body)) } : {}) });
      return body === undefined ? new Response(null, { status }) : new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
    },
  });
}

it("lists new-device notices with GET /v1/devices/notices", async () => {
  const seen: Seen[] = [];
  const answer = await client(seen, 200, { notices: [notice] }).e2eNotices();
  expect(seen).toEqual([{ method: "GET", url: "http://gateway.invalid/v1/devices/notices" }]);
  expect(answer.notices).toEqual([notice]);
});

it("dismisses a notice by the device id, encoded, with the signed body, and reads the 204", async () => {
  const seen: Seen[] = [];
  const body = { dismisserDeviceId: "dev_root00000001", signature: "c2ln" };
  await expect(client(seen, 204).dismissE2eNotice("dev_a/b", body)).resolves.toEqual({});
  expect(seen).toEqual([{ method: "POST", url: "http://gateway.invalid/v1/devices/dev_a%2Fb/notice/dismiss", body }]);
});

it("throws a refused dismissal with its code", async () => {
  const refusal = { error: { message: "only an older device dismisses", type: "forbidden", code: "dismisser_not_older" } };
  const error = await client([], 403, refusal).dismissE2eNotice("dev_a", { dismisserDeviceId: "dev_b", signature: "c2ln" }).catch((caught: unknown) => caught);
  expect(error).toBeInstanceOf(CoreError);
  expect(error).toMatchObject({ status: 403, code: "dismisser_not_older" });
});

it("reads the person's open reset with GET /v1/devices/reset", async () => {
  const seen: Seen[] = [];
  expect(await client(seen, 200, { reset }).e2eDeviceReset()).toEqual({ reset });
  expect(await client(seen, 200, { reset: null }).e2eDeviceReset()).toEqual({ reset: null });
  expect(seen).toEqual([
    { method: "GET", url: "http://gateway.invalid/v1/devices/reset" },
    { method: "GET", url: "http://gateway.invalid/v1/devices/reset" },
  ]);
});

it("cancels the reset with POST /v1/devices/reset/cancel and the signed body", async () => {
  const seen: Seen[] = [];
  const body = { resetId: "drs_1", deviceId: "dev_root00000001", signature: "c2ln" };
  const canceled = await client(seen, 200, { ...reset, state: "canceled", closedBy: "dev_root00000001" }).cancelE2eDeviceReset(body);
  expect(seen).toEqual([{ method: "POST", url: "http://gateway.invalid/v1/devices/reset/cancel", body }]);
  expect(canceled.state).toBe("canceled");
});

it("claims the reset with POST /v1/devices/reset/claim, and throws not-ready with its code", async () => {
  const seen: Seen[] = [];
  const body = { resetId: "drs_1", claimCode: "ABCD-EFGH", name: "New phone", encryptionKey: "ZW5j", signingKey: "c2ln" };
  const refusal = { error: { message: "the reset is not ready", type: "conflict", code: "device_reset_not_ready" } };
  const error = await client(seen, 409, refusal).claimE2eDeviceReset(body).catch((caught: unknown) => caught);
  expect(seen).toEqual([{ method: "POST", url: "http://gateway.invalid/v1/devices/reset/claim", body }]);
  expect(error).toMatchObject({ status: 409, code: "device_reset_not_ready" });
});

it("starts, reads and cancels a member's device reset on /v1/orgs/members/{userId}/device-reset", async () => {
  const seen: Seen[] = [];
  const started = await client(seen, 201, { ...reset, claimCode: "ABCD-EFGH" }).startMemberDeviceReset("usr_a/b");
  expect(started.claimCode).toBe("ABCD-EFGH");
  expect(await client(seen, 200, { reset }).memberDeviceReset("usr_a/b")).toEqual({ reset });
  expect((await client(seen, 200, { ...reset, state: "canceled" }).cancelMemberDeviceReset("usr_a/b")).state).toBe("canceled");
  const url = "http://gateway.invalid/v1/orgs/members/usr_a%2Fb/device-reset";
  expect(seen).toEqual([
    { method: "POST", url, body: {} },
    { method: "GET", url },
    { method: "DELETE", url },
  ]);
});

it("sends requireDeviceApprovals, null included, with PUT /v1/orgs/settings", async () => {
  const seen: Seen[] = [];
  const settings = { chatRetentionDays: 90, agentSubscriptions: true, requireDeviceApprovals: true, defaults: { chatRetentionDays: 90, agentSubscriptions: true } };
  const answer = await client(seen, 200, settings).setOrgSettings({ requireDeviceApprovals: true });
  await client(seen, 200, settings).setOrgSettings({ requireDeviceApprovals: null });
  expect(seen).toEqual([
    { method: "PUT", url: "http://gateway.invalid/v1/orgs/settings", body: { requireDeviceApprovals: true } },
    { method: "PUT", url: "http://gateway.invalid/v1/orgs/settings", body: { requireDeviceApprovals: null } },
  ]);
  expect(answer.requireDeviceApprovals).toBe(true);
});
