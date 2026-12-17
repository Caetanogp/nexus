/** This phone as Gateway's session server knows it: its device id, and the key that signs its proof. */
import type { CoreClient } from "@nexus/kit";
import { type DeviceKey, b64u } from "@nexus/kit/e2e";
import { thisDevice } from "@nexus/kit/pairing";
import { DEVICE_NAME } from "./code-reader";
import { createDeviceKey, loadDeviceKey } from "./device-key";
import { forgetDevices, readDevices } from "./remote-cache";

export interface ServerIdentity {
  deviceId: string;
  holder: DeviceKey;
}

/**
 * This phone's device: its key, and its row in the person's devices (registered now when it has none). A pending row is
 * enough: the person's sign-in and this phone's own consent replace an approval. A revoked one is not.
 */
export async function phoneIdentity(core: CoreClient): Promise<ServerIdentity> {
  const holder = (await loadDeviceKey()) ?? (await createDeviceKey());
  let self = thisDevice((await readDevices(core)).devices, holder);
  if (!self) {
    self = thisDevice((await readDevices(core, { fresh: true })).devices, holder);
  }
  if (!self) {
    await core.registerE2eDevice({ name: DEVICE_NAME, encryptionKey: b64u(holder.encryptionKey), signingKey: b64u(holder.signingKey) });
    forgetDevices(core);
    self = thisDevice((await readDevices(core, { fresh: true })).devices, holder);
  }
  if (!self || self.state === "revoked") throw new Error("This phone isn't one of your devices.");
  return { deviceId: self.id, holder };
}
