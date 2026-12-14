import type { LinkSocket } from "@nexus/kit/link/device-link";
import { requireOptionalNativeModule } from "expo";
import { type LinkSocketNative, pinnedLinkSockets } from "./pinned-link-socket";

/** React Native's WebSocket, which takes headers as its third argument on iOS and Android alike. */
type NativeSocket = new (url: string, protocols: null, options?: { headers: Record<string, string> }) => LinkSocket;

/**
 * The platform's WebSocket for a device link: Gateway's relay leg at the address and with the headers the kit's
 * `computerLinkConnect` gives, or a computer's direct private address from its `hello` (no headers: the link's own
 * handshake authenticates both ends). The kit builds the request; this only opens it.
 */
export function openLinkSocket(url: string, headers?: Record<string, string>): LinkSocket {
  return new (WebSocket as unknown as NativeSocket)(url, null, headers ? { headers } : undefined);
}

const pinnedNative = requireOptionalNativeModule<LinkSocketNative>("NexusLinkSocket");

/**
 * A computer's `wss://` direct address with its certificate pinned (section 10.9, `pinned-link-socket.ts`). Only
 * Android builds have the module (`modules/link-socket`); `undefined` elsewhere, and in a client without it (Expo Go),
 * where Android then stays on the relay.
 */
export const openPinnedLinkSocket: ((url: string, pin: string) => LinkSocket) | undefined = pinnedNative ? pinnedLinkSockets(pinnedNative) : undefined;
