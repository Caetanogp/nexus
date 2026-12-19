/**
 * Gateway's session server on the platform (`@nexus/kit/session-server`): one client per signed-in account, its socket
 * opened with this phone's device key and proof, closed in the background and resumed in the foreground, and checked
 * again on a network change. The device links take it as their carrier (`use-computer-links.ts`), so requests,
 * commands and control go through it for every computer it knows.
 *
 * It runs only once the person enabled Remote control on this phone (`remote-control-consent.ts`). Before that, the
 * phone uses the sealed path and the device links, as before.
 */
import type { CoreClient } from "@nexus/kit";
import { sign } from "@nexus/kit/e2e";
import { gatewayOrigin } from "@nexus/kit/link/protocol";
import { SessionServerClient } from "@nexus/kit/session-server";
import { isCloudComputer, sessionServerLiveHeaders } from "@nexus/kit/session-server-protocol";
import { addNetworkStateListener } from "expo-network";
import { useEffect, useMemo, useState, useSyncExternalStore } from "react";
import { AppState } from "react-native";
import { useAuth } from "./auth";
import type { LinkCarrier } from "./computer-links";
import { openServerSocket } from "./link-socket";
import { gatewayNow } from "./remote-cache";
import { consentHeaders } from "./server-consent";
import { phoneIdentity, type ServerIdentity } from "./server-identity";
import { NOTHING_SERVED, servedCloud, type ServedCloud } from "./server-sessions";
import { serverCarrier } from "./session-server-carrier";
import { remoteControlConsent, remoteControlOn } from "./remote-control-consent-store";

export interface SessionServer {
  core: CoreClient;
  connection: SessionServerClient;
  carrier: LinkCarrier;
  /** This phone's device, once a socket opened with it. */
  identity(): ServerIdentity | undefined;
  /** Fresh proof headers for the session server's HTTP reads. */
  proof(): Promise<Record<string, string>>;
}

/** Sessions per page of `GET /v1/computers/sessions`. */
const LIST_PAGE = 100;

const owners = new WeakMap<CoreClient, { server: SessionServer; close: () => void }>();

/** The session server of this signed-in client (`core`). */
export function sessionServer(core: CoreClient, gateway: string): SessionServer {
  const held = owners.get(core);
  if (held) return held.server;
  const origin = gatewayOrigin(gateway);
  let identity: ServerIdentity | undefined;
  const proof = async () => {
    identity ??= await phoneIdentity(core);
    const { deviceId, holder } = identity;
    return sessionServerLiveHeaders({ gatewayOrigin: origin, deviceId, now: gatewayNow(core), sign: (message) => sign(holder, message) });
  };
  const recordConsent = async () => {
    identity ??= await phoneIdentity(core);
    await core.recordServerConsent(await consentHeaders(core, gateway, identity));
  };
  const connection = new SessionServerClient({
    open: async () => core.computersLiveConnect(await proof(), openServerSocket),
    // Gateway has no record of the consent this phone keeps: record it, and try once more.
    recordConsent,
    listSessions: async (cursor) => core.serverSessions(await proof(), { ...(cursor ? { cursor } : {}), limit: LIST_PAGE }),
  });
  // Gateway's record follows this phone's consent: sent again once per sign-in while it is yes (it is idempotent).
  let recorded = false;
  // The socket is open only in the foreground, and only once the person enabled Remote control on this phone.
  const follow = () => {
    const on = remoteControlOn();
    if (on && !recorded) {
      recorded = true;
      void recordConsent().catch(() => { recorded = false; });
    }
    connection.setForeground(on && AppState.currentState === "active");
  };
  const foreground = AppState.addEventListener("change", follow);
  const consent = remoteControlConsent.subscribe(follow);
  void remoteControlConsent.load();
  follow();
  let network: string | undefined;
  const networkChanges = addNetworkStateListener((state) => {
    const now = `${state.type ?? ""}:${state.isConnected ?? ""}:${state.isInternetReachable ?? ""}`;
    if (network !== undefined && now !== network && state.isConnected !== false && remoteControlOn()) connection.networkChanged();
    network = now;
  });
  const server: SessionServer = { core, connection, carrier: serverCarrier(connection, remoteControlOn), identity: () => identity, proof };
  owners.set(core, {
    server,
    close: () => {
      foreground.remove();
      consent();
      networkChanges.remove();
      connection.close();
    },
  });
  return server;
}

/** Sign-out, or another organization: the socket closes for good. */
export function closeSessionServer(core: CoreClient) {
  owners.get(core)?.close();
  owners.delete(core);
}

/** The signed-in client's session server while this phone may use it, else `undefined`. */
export function useSessionServer(): SessionServer | undefined {
  const { core, gateway } = useAuth();
  // The person's consent turns it on without a restart.
  const on = useSyncExternalStore(remoteControlConsent.subscribe, remoteControlOn, () => false);
  useEffect(() => { void remoteControlConsent.load(); }, []);
  const server = core && gateway && on ? sessionServer(core, gateway) : undefined;
  useSyncExternalStore(
    (listener) => (server ? server.connection.subscribe(listener) : () => {}),
    () => (server ? server.connection.state : undefined),
    () => undefined,
  );
  return server;
}

/** The session server, when it serves sessions now, and the computer that runs `sessionId` there. */
export function useServedSession(sessionId: string): { server: SessionServer; computerId: string } | undefined {
  const server = useSessionServer();
  const subscribe = (listener: () => void) => (server ? server.connection.subscribe(listener) : () => {});
  const serves = useSyncExternalStore(subscribe, () => !!server?.connection.serves, () => false);
  const computerId = useSyncExternalStore(
    subscribe,
    () => (server?.connection.serves ? server.connection.computerOf(sessionId) : undefined),
    () => undefined,
  );
  // A session the list does not name yet (a link, a notification): read the list once more.
  useEffect(() => {
    if (server && serves && sessionId && !computerId) void server.connection.refreshSessions().catch(() => undefined);
  }, [server, serves, computerId, sessionId]);
  return server && computerId ? { server, computerId } : undefined;
}

/** Whether the session's computer is a cloud machine: Gateway runs it, and no device link or computer request reaches it. */
export function useCloudMachine(served: { server: SessionServer; computerId: string } | undefined): boolean {
  const connection = served?.server.connection;
  return useSyncExternalStore(
    (listener) => (connection ? connection.subscribe(listener) : () => {}),
    () => !!connection && !!served && isCloudComputer(connection.computer(served.computerId)),
    () => false,
  );
}

/**
 * Whether the session server serves `sessionId` (a cloud session's `cs_…`) on a cloud machine: it then opens on the
 * served screen, as a computer's session does. `undefined` asks nothing.
 */
export function useServedCloudSession(sessionId: string | undefined): boolean {
  const served = useServedSession(sessionId ?? "");
  return useCloudMachine(sessionId ? served : undefined);
}

/** What the session server serves of the person's cloud sessions now (`servedCloud`); nothing while it does not serve. */
export function useServedCloud(): ServedCloud {
  const server = useSessionServer();
  const [revision, setRevision] = useState(0);
  useEffect(() => server?.connection.subscribe(() => setRevision((n) => n + 1)), [server]);
  return useMemo(() => {
    const connection = server?.connection;
    return connection ? servedCloud(connection.serves, connection.computers(), connection.threads()) : NOTHING_SERVED;
    // `revision` says when the server's computers or sessions changed.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [server, revision]);
}
