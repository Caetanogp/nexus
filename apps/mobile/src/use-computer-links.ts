/**
 * The app's device links (`computer-links.ts`) on the platform: React Native's WebSocket (and on Android the app's
 * pinned TLS socket for direct addresses), Gateway's relay leg, the phone's device key, the remembered direct address
 * in the app's store, the app's foreground, and network changes (`expo-network`). One manager per signed-in client.
 */
import type { CoreClient } from "@nexus/kit";
import { b64u, fromB64u, sign, signBytes, verifyBytes } from "@nexus/kit/e2e";
import { trustedDevices } from "@nexus/kit/device-trust";
import { gatewayOrigin } from "@nexus/kit/link/protocol";
import { loadMachineDevices, type MachineDevice, MachineDeviceList, machineDeviceKey, vouchedDevices } from "@nexus/kit/machine-devices";
import { RunnerTrustError, trustedRunner } from "@nexus/kit/remote-control";
import { addNetworkStateListener } from "expo-network";
import { useEffect, useMemo, useSyncExternalStore } from "react";
import { AppState, Platform } from "react-native";
import { useAuth } from "./auth";
import { ComputerLinks, type LinkPeerInfo, type LinkState, type LinkStatus, readRemembered } from "./computer-links";
import { computerAccount, verifiedPresence } from "./computers";
import { openLinkSocket, openPinnedLinkSocket } from "./link-socket";
import { DEVICES_TTL_MS, gatewayNow, onTrustChange } from "./remote-cache";
import { load, save } from "./store";
import { closeSessionServer, sessionServer } from "./use-session-server";


const managers = new WeakMap<CoreClient, { links: ComputerLinks; close: () => void }>();

/**
 * The device links of this signed-in client (`core`). A trust change on this phone (a registration, an approval, a
 * removal: `forgetDevices`) closes every link and forgets what was verified, so each opens again only after this
 * phone verifies its computer anew.
 */
export function computerLinks(core: CoreClient, gateway: string): ComputerLinks {
  const held = managers.get(core);
  if (held) return held.links;
  const origin = gatewayOrigin(gateway);
  // The account (who this phone is, its devices) is read once and kept as the devices list is: a reconnect reads nothing.
  let account: { at: number; value: Promise<Awaited<ReturnType<typeof computerAccount>>> } | undefined;
  // Computers this phone could not verify as a destination, and when: not read again on every attempt.
  const notDestinations = new Map<string, number>();
  // Gateway's same-machine vouches, unchecked: read once, and again only when a link meets a device it does not know.
  const machineDevices = new MachineDeviceList(() => loadMachineDevices(() => core.machineDevices()));
  const readAccount = (fresh: boolean) => {
    if (fresh || !account || Date.now() - account.at >= DEVICES_TTL_MS) {
      const value = computerAccount(core, gateway);
      account = { at: Date.now(), value };
      value.catch(() => { if (account?.value === value) account = undefined; });
    }
    return account.value;
  };
  const links = new ComputerLinks({
    // Gateway's session server carries every computer it knows, once the person enabled Remote control on this phone.
    carrier: sessionServer(core, gateway).carrier,
    async peer(computerId): Promise<LinkPeerInfo | undefined> {
      const refused = notDestinations.get(computerId);
      if (refused !== undefined && Date.now() - refused < DEVICES_TTL_MS) return undefined;
      let held = await readAccount(false);
      let presence = await verifiedPresence(core, held, computerId);
      if (!presence) {
        // Not verified with what was kept: read the account (and its devices) again once.
        held = await readAccount(true);
        presence = await verifiedPresence(core, held, computerId);
      }
      if (!presence) {
        notDestinations.set(computerId, Date.now());
        return undefined;
      }
      const account = held;
      const runner = await trustedRunner(account.devices, account.sender, presence.runnerDeviceId).catch((error: unknown) => {
        if (error instanceof RunnerTrustError) return undefined;
        throw error;
      });
      const signingKey = runner?.signingKey ? fromB64u(runner.signingKey) : undefined;
      if (!runner || signingKey?.length !== 32) {
        notDestinations.set(computerId, Date.now());
        return undefined;
      }
      const { holder } = account.sender;
      const scope = { gatewayOrigin: origin, tenantId: account.scope.tenantId, personId: account.scope.personId, computerId };
      // A device the runner vouches for as on the same machine: each row checked against this phone's own trust.
      const vouched = async (rows: MachineDevice[], fresh: boolean) => {
        const held = fresh ? await readAccount(true) : account;
        const { sender } = held;
        const trust = await trustedDevices(held.devices, { deviceId: sender.deviceId, encryptionKey: sender.holder.encryptionKey, signingKey: sender.holder.signingKey, holder: sender.holder, ...(sender.trust ? { trust: sender.trust } : {}) });
        return vouchedDevices({ rows, scope, computerId, runnerDeviceId: runner.id, devices: held.devices, trust, verify: verifyBytes });
      };
      return {
        scope,
        deviceId: account.sender.deviceId,
        sign: (message) => signBytes(holder, message),
        signText: (message) => sign(holder, message),
        computer: { runnerDeviceId: runner.id, signingKey, sameMachine: (deviceId) => machineDeviceKey(machineDevices, deviceId, vouched) },
      };
    },
    relay: (computerId, proof) => core.computerLinkConnect(computerId, proof, openLinkSocket),
    dial: ({ url, cert }) => {
      if (cert === undefined) return openLinkSocket(url);
      // A pinned address goes over the pinned socket or not at all: never as a plain one.
      if (!openPinnedLinkSocket) throw new Error("This app can't open a pinned connection.");
      return openPinnedLinkSocket(url, cert);
    },
    remembered: {
      get: (computerId) => readRemembered(load<unknown>(directKey(computerId))),
      set: (computerId, target) => save(directKey(computerId), target),
    },
    gatewayNow: () => gatewayNow(core),
    verify: verifyBytes,
    // Android's release builds refuse cleartext `ws://`, and the app does not open that up: there, only the direct
    // path over TLS with the computer's certificate pinned (section 10.9), through the app's own module. Without the
    // module (Expo Go), the relay only.
    direct: Platform.OS !== "android" ? "ws" : openPinnedLinkSocket ? "tls" : "off",
  });
  links.setForeground(AppState.currentState === "active");
  // Links live only in the foreground: the app closes every one on its way to the background, and resumes them back.
  const foreground = AppState.addEventListener("change", (state) => links.setForeground(state === "active"));
  // A new network (Wi-Fi to cellular, a new Wi-Fi) can leave a link dead without a word: check each one.
  let network: string | undefined;
  const networkChanges = addNetworkStateListener((state) => {
    const now = `${state.type ?? ""}:${state.isConnected ?? ""}:${state.isInternetReachable ?? ""}`;
    if (network !== undefined && now !== network && state.isConnected !== false) links.networkChanged();
    network = now;
  });
  const untrust = onTrustChange(core, () => {
    account = undefined;
    notDestinations.clear();
    machineDevices.forget();
    links.reset();
  });
  managers.set(core, {
    links,
    close: () => {
      foreground.remove();
      networkChanges.remove();
      untrust();
      links.close();
    },
  });
  return links;
}

/** Sign-out, or another organization: this client's links close for good, and nothing of them stays. */
export function closeComputerLinks(core: CoreClient) {
  managers.get(core)?.close();
  managers.delete(core);
  closeSessionServer(core);
}

/** Closes the signed-in client's links when it signs out or switches organization. Mounted once, in the app's layout. */
export function useComputerLinksOwner() {
  const { core } = useAuth();
  useEffect(() => {
    if (!core) return;
    return () => closeComputerLinks(core);
  }, [core]);
}

/**
 * Not a secret: the computer's private network address that last answered, kept so the next open tries it first, as
 * `{url, cert?}` (`cert`: the pin on Android's TLS path). Kept before as a plain URL string, which still reads.
 */
function directKey(computerId: string) {
  return `link-direct:${b64u(new TextEncoder().encode(computerId))}`;
}

/** The signed-in client's device links, or `undefined` before sign-in. */
export function useComputerLinks(): ComputerLinks | undefined {
  const { core, gateway } = useAuth();
  return core && gateway ? computerLinks(core, gateway) : undefined;
}

/**
 * Keeps a link to `computerId` open while the calling screen is mounted, and returns its status. No computer (or no
 * sign-in): `idle`.
 */
export function useComputerLink(computerId: string | undefined): { links?: ComputerLinks; status: LinkStatus } {
  const links = useComputerLinks();
  useEffect(() => {
    if (!links || !computerId) return;
    return links.acquire(computerId);
  }, [links, computerId]);
  const status = useSyncExternalStore(
    (listener) => (links && computerId ? links.subscribe(computerId, listener) : () => {}),
    () => (links && computerId ? links.status(computerId) : "idle"),
    () => "idle" as LinkStatus,
  );
  return { links, status };
}

/** A computer's link as the screens name it (`direct`, `relay`, `connecting`, `asleep`, `offline`, `error`). */
export function useComputerLinkState(computerId: string | undefined): LinkState | undefined {
  const links = useComputerLinks();
  const key = useSyncExternalStore(
    (listener) => (links && computerId ? links.subscribe(computerId, listener) : () => {}),
    () => (links && computerId ? JSON.stringify(links.state(computerId) ?? null) : "null"),
    () => "null",
  );
  return useMemo(() => (JSON.parse(key) as LinkState | null) ?? undefined, [key]);
}

/** Re-renders on any link's status change and on a new connected list: for lists of computers. */
export function useLinksVersion(links: ComputerLinks | undefined): number {
  return useSyncExternalStore(
    (listener) => (links ? links.subscribeAll(() => { version++; listener(); }) : () => {}),
    () => version,
    () => version,
  );
}
let version = 0;
