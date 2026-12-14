import type { LinkSocket } from "@nexus/kit/link/device-link";

/**
 * The direct path over TLS on Android (device link section 10.9): a WebSocket to a computer's `wss://` private address
 * whose TLS accepts exactly the certificate with the pin from the computer's `hello.directTls`, and ignores names,
 * dates and the chain. The app's own native module does the socket (`modules/link-socket`, OkHttp); this wraps it in
 * the kit's {@link LinkSocket}, so the link code uses it as it uses React Native's WebSocket.
 *
 * Bytes cross the bridge as `Uint8Array` both ways: Expo modules read a `Uint8Array` argument as a Kotlin `ByteArray`,
 * and turn a `ByteArray` in an event's body into a `Uint8Array`. A message event here carries an `ArrayBuffer`.
 *
 * Pure TypeScript over the module's interface, so vitest runs it with a fake module. `link-socket.ts` gives it the
 * real one.
 */

/** What the native module sends, each event naming the socket by the id `open` was given. */
export interface LinkSocketNativeEvents {
  open: { id: string };
  /** A binary frame (`data`), or a text frame (`text`), which the link never uses. */
  message: { id: string; data?: Uint8Array; text?: string };
  /** The socket closed, with the close frame's code (1005 when it had none). */
  close: { id: string; code: number; reason?: string };
  /** The socket failed: no connection, a TLS failure (a certificate that does not match the pin), an HTTP refusal. */
  error: { id: string; message?: string };
}

/** The native module `NexusLinkSocket` (Android only). */
export interface LinkSocketNative {
  /** Starts connecting. Throws on a URL that is not `wss://` or a pin that is not 43 characters of base64url. */
  open(id: string, url: string, pin: string): void;
  /** One binary frame. Nothing happens for a socket that is gone. */
  send(id: string, data: Uint8Array): void;
  /** Closes gracefully when open (a `close` event follows), and at once while connecting (a `close` event follows too). */
  close(id: string, code: number, reason: string): void;
  addListener<E extends keyof LinkSocketNativeEvents>(event: E, listener: (event: LinkSocketNativeEvents[E]) => void): { remove(): void };
}

const CONNECTING = 0;
const OPEN = 1;
const CLOSING = 2;
const CLOSED = 3;
/** The close code a WebSocket reports when it ended without a close frame. */
const ABNORMAL = 1006;

/** Opens pinned sockets on one native module: `(url, pin) => LinkSocket`. */
export function pinnedLinkSockets(native: LinkSocketNative): (url: string, pin: string) => LinkSocket {
  const live = new Map<string, PinnedSocket>();
  let next = 0;
  let listening = false;
  const listen = () => {
    if (listening) return;
    listening = true;
    native.addListener("open", (event) => live.get(event.id)?.opened());
    native.addListener("message", (event) => live.get(event.id)?.received(event));
    native.addListener("close", (event) => live.get(event.id)?.ended(event.code, event.reason));
    native.addListener("error", (event) => live.get(event.id)?.failed(event.message));
  };
  return (url, pin) => {
    listen();
    const id = `link-${++next}`;
    const socket = new PinnedSocket(id, native, () => live.delete(id));
    live.set(id, socket);
    try {
      native.open(id, url, pin);
    } catch (error) {
      // The link sets its handlers after this returns: tell them on the next turn.
      setTimeout(() => socket.failed(error instanceof Error ? error.message : undefined), 0);
    }
    return socket;
  };
}

class PinnedSocket implements LinkSocket {
  readyState = CONNECTING;
  binaryType = "arraybuffer";
  onopen: ((event: never) => void) | null = null;
  onerror: ((event: never) => void) | null = null;
  onclose: ((event: never) => void) | null = null;
  onmessage: ((event: never) => void) | null = null;

  constructor(private readonly id: string, private readonly native: LinkSocketNative, private readonly forget: () => void) {}

  send(data: ArrayBuffer | Uint8Array) {
    if (this.readyState !== OPEN) throw new Error("The connection is not open.");
    this.native.send(this.id, data instanceof Uint8Array ? data : new Uint8Array(data));
  }

  close(code = 1000, reason = "") {
    if (this.readyState === CLOSING || this.readyState === CLOSED) return;
    this.readyState = CLOSING;
    this.native.close(this.id, code, reason);
  }

  opened() {
    if (this.readyState !== CONNECTING) return;
    this.readyState = OPEN;
    this.onopen?.({} as never);
  }

  received(event: LinkSocketNativeEvents["message"]) {
    if (this.readyState !== OPEN) return;
    this.onmessage?.({ data: event.data ? arrayBuffer(event.data) : event.text ?? "" } as never);
  }

  ended(code: number, reason?: string) {
    if (this.readyState === CLOSED) return;
    this.readyState = CLOSED;
    this.forget();
    this.onclose?.({ code, reason: reason ?? "" } as never);
  }

  /** As React Native's WebSocket: an error, then a close without a close frame. */
  failed(message?: string) {
    if (this.readyState === CLOSED) return;
    this.readyState = CLOSED;
    this.forget();
    this.onerror?.({ message: message ?? "The connection failed." } as never);
    this.onclose?.({ code: ABNORMAL, reason: "" } as never);
  }
}

/** The bytes as an `ArrayBuffer` of their own (a view's buffer may hold more). */
function arrayBuffer(bytes: Uint8Array): ArrayBuffer {
  if (bytes.byteOffset === 0 && bytes.byteLength === bytes.buffer.byteLength && bytes.buffer instanceof ArrayBuffer) return bytes.buffer;
  return bytes.slice().buffer as ArrayBuffer;
}
