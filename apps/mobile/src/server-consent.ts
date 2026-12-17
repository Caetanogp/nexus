/**
 * This phone's Remote control consent on Gateway (`PUT` and `DELETE /v1/computers/consent`), signed with the device's
 * `consent` proof. Gateway's record follows the consent kept on this phone (`remote-control-consent.ts`), never the
 * other way round: no answer here sets or clears the phone's own.
 */
import type { CoreClient } from "@nexus/kit";
import { sign } from "@nexus/kit/e2e";
import { gatewayOrigin } from "@nexus/kit/link/protocol";
import { thisDevice } from "@nexus/kit/pairing";
import { sessionServerHeaders } from "@nexus/kit/session-server-protocol";
import { loadDeviceKey } from "./device-key";
import { gatewayNow, readDevices } from "./remote-cache";
import type { ServerIdentity } from "./server-identity";

/** The `consent` proof headers of this phone's device. */
export function consentHeaders(core: CoreClient, gateway: string, identity: ServerIdentity): Promise<Record<string, string>> {
  return sessionServerHeaders("consent", {
    gatewayOrigin: gatewayOrigin(gateway),
    deviceId: identity.deviceId,
    now: gatewayNow(core),
    sign: (message) => sign(identity.holder, message),
  });
}

/**
 * Withdraws this phone's consent on Gateway, before a sign-out takes its token and key. A phone with no device yet has
 * nothing to withdraw. Failures are left to Gateway: the device's key goes with the sign-out, so it cannot open a
 * socket again.
 */
export async function withdrawConsent(core: CoreClient, gateway: string): Promise<void> {
  const holder = await loadDeviceKey();
  if (!holder) return;
  const self = thisDevice((await readDevices(core)).devices, holder);
  if (!self || self.state === "revoked") return;
  await core.withdrawServerConsent(await consentHeaders(core, gateway, { deviceId: self.id, holder }));
}
