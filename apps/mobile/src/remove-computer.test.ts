import { CoreError, type CoreClient, type E2eDevice, type RevokeDeviceRequest } from "@nexus/kit";
import { b64u, fromB64u, generateDeviceKey, revocationMessage, verify, type DeviceKey } from "@nexus/kit/e2e";
import { beforeEach, expect, it, vi } from "vitest";
import { removeText } from "./computer-status";

// Remove and revoke on Computers: the phone revokes the computer's device with its own key, and never itself.

const phone = vi.hoisted(() => ({ value: undefined as unknown }));
vi.mock("react-native", () => ({ AppState: { currentState: "active", addEventListener: () => ({ remove() {} }) } }));
vi.mock("expo-router", () => ({ useFocusEffect: () => undefined }));
vi.mock("./auth", () => ({ useAuth: () => ({}), useCore: () => undefined }));
vi.mock("./code-reader", () => ({ ensurePhoneDevice: async () => phone.value }));
vi.mock("./computer-journal", () => ({ computerJournal: vi.fn() }));
vi.mock("./server-identity", () => ({ phoneIdentity: vi.fn() }));
vi.mock("./remote-control-consent-store", () => ({ remoteControlOn: () => false }));
vi.mock("./computer-session", () => ({ computerSession: vi.fn() }));
vi.mock("./pending-approvals", () => ({ pendingApprovals: async () => [] }));
vi.mock("./use-computer-links", () => ({ useComputerLink: () => ({ status: "idle" }), useComputerLinks: () => undefined, useLinksVersion: () => 0, computerLinks: () => undefined }));

const { listRemovalAvailable, phoneApprover, removeComputer, removeFromList } = await import("./computers");

const row = (id: string, key: DeviceKey, state: E2eDevice["state"] = "trusted"): E2eDevice => ({
  id, name: id, kind: "device", state, encryptionKey: b64u(key.encryptionKey), signingKey: b64u(key.signingKey),
  approvedBy: null, approvalSignature: null, createdAt: "2026-11-01T00:00:00Z", approvedAt: "2026-11-01T00:00:00Z", revokedAt: null,
});

let holder: DeviceKey;
let devices: E2eDevice[];
let sent: { id: string; body: RevokeDeviceRequest }[];
let core: CoreClient;
beforeEach(async () => {
  holder = await generateDeviceKey();
  devices = [row("dev_phone", holder), row("dev_mac", await generateDeviceKey()), row("dev_old", await generateDeviceKey(), "revoked")];
  sent = [];
  phone.value = { list: { devices }, trust: "approvals", holder, self: devices[0] };
  core = {
    me: async () => ({ user: { id: "person" }, tenant: { id: "tenant" } }),
    revokeE2eDevice: async (id: string, body: RevokeDeviceRequest) => { sent.push({ id, body }); return { ...devices.find((d) => d.id === id)!, state: "revoked" }; },
  } as unknown as CoreClient;
});

it("revokes the computer's device, signed by this phone", async () => {
  await removeComputer(core, "https://gateway.test", "dev_mac");
  expect(sent).toHaveLength(1);
  expect(sent[0]!.id).toBe("dev_mac");
  expect(sent[0]!.body.revokerDeviceId).toBe("dev_phone");
  expect(await verify(holder.signingKey, revocationMessage("dev_mac"), fromB64u(sent[0]!.body.signature)!)).toBe(true);
});

it("never revokes this phone, an unknown device, or one revoked already", async () => {
  await expect(removeComputer(core, "https://gateway.test", "dev_phone")).rejects.toThrow("not one of your devices");
  await expect(removeComputer(core, "https://gateway.test", "dev_gone")).rejects.toThrow("not one of your devices");
  await removeComputer(core, "https://gateway.test", "dev_old");
  expect(sent).toHaveLength(0);
});

// Remove from list: Gateway takes an offline computer off the list, and its device stays.

const listing = (answer: () => Promise<unknown>) => {
  const removed: string[] = [];
  const client = { removeComputerFromList: async (id: string) => { removed.push(id); return answer(); } } as unknown as CoreClient;
  return { client, removed };
};

it("removes an offline computer from the list and revokes nothing", async () => {
  const { client, removed } = listing(async () => ({}));
  expect(await removeFromList(client, "https://a.test", "c1")).toBe("removed");
  expect(removed).toEqual(["c1"]);
  expect(sent).toHaveLength(0);
  expect(listRemovalAvailable("https://a.test")).toBe(true);
});

it("counts a computer gone already as removed, and says when it is online", async () => {
  expect(await removeFromList(listing(async () => { throw new CoreError(404, "no such computer", "computer_not_found"); }).client, "https://b.test", "c1")).toBe("removed");
  expect(await removeFromList(listing(async () => { throw new CoreError(409, "the computer is online", "computer_online"); }).client, "https://b.test", "c1")).toBe("online");
  expect(listRemovalAvailable("https://b.test")).toBe(true);
  await expect(removeFromList(listing(async () => { throw new CoreError(500, "boom"); }).client, "https://b.test", "c1")).rejects.toThrow("boom");
});

it("hides Remove from list for a Gateway without the route, and only for that one", async () => {
  expect(await removeFromList(listing(async () => { throw new CoreError(404, "Not found", "not_found"); }).client, "https://old.test", "c1")).toBe("unsupported");
  expect(listRemovalAvailable("https://old.test")).toBe(false);
  expect(listRemovalAvailable("https://new.test")).toBe(true);
  expect(listRemovalAvailable(undefined)).toBe(false);
});

it("says what Remove does before it does it", () => {
  expect(removeText("MacBook")).toBe("This revokes MacBook's device. It stops syncing to this account, and this phone can't use it, until you set it up again on that computer.");
});

it("warns more when the computer is the one that approved this phone", () => {
  const approved = devices.map((device) => device.id === "dev_phone" ? { ...device, approvedBy: "dev_mac" } : device);
  expect(phoneApprover(approved, holder)).toBe("dev_mac");
  expect(phoneApprover(devices, holder)).toBeUndefined();
  const text = removeText("MacBook", true);
  expect(text).toContain("MacBook approved this phone.");
  expect(text).toContain("this phone can stop trusting devices MacBook approved later");
  expect(text).toContain("other computers may stop showing here until you set them up again too");
  expect(removeText("MacBook", false)).not.toContain("approved this phone");
});
