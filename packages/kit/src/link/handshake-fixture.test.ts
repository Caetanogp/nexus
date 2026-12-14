import { existsSync, readFileSync } from "node:fs";
import { ed25519, x25519 } from "@noble/curves/ed25519.js";
import { describe, expect, it } from "vitest";
import { type LinkSocket, openDeviceLink } from "./device-link";
import { NoiseInitiator, NoiseResponder } from "./noise";
import { base64, frameObject, FrameReader, fromBase64, linkAuthMessage, linkPrologue, readHello } from "./protocol";

/**
 * The shared fixture the computer side makes with fixed keys and ephemerals (`handshake-v1.fixture.json`, written by
 * the computer's `nexus-link` fixture test), replayed byte for byte by the phone's code: the prologue, both Noise
 * messages, the handshake hash, both `auth` messages and every transport message. Skipped while the file is absent.
 */
const FIXTURE = new URL("./handshake-v1.fixture.json", import.meta.url);

type Sealed = { from: "phone" | "computer"; json: string; plaintext: string; ciphertext: string; signedBytes?: string };
type Device = { deviceId: string; signingSeed: string; signingKey: string; ephemeralSecret: string; ephemeralPublic: string };
interface Fixture {
  protocol: string;
  binding: { gatewayOrigin: string; tenantId: string; personId: string; computerId: string };
  prologue: string;
  phone: Device;
  computer: Device;
  handshake: { message1: string; message2: string; hash: string };
  auth: { computer: Sealed; phone: Sealed };
  transport: Sealed[];
}

const hex = (text: string) => Uint8Array.from(text.match(/../g) ?? [], (byte) => parseInt(byte, 16));
const toHex = (bytes: Uint8Array) => Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");

describe.skipIf(!existsSync(FIXTURE))("the computer's handshake fixture", () => {
  const fixture = existsSync(FIXTURE) ? (JSON.parse(readFileSync(FIXTURE, "utf8")) as Fixture) : (undefined as never);

  it("has the prologue, keys and ephemerals the contract derives", () => {
    expect(fixture.protocol).toBe("Noise_NN_25519_ChaChaPoly_SHA256");
    expect(toHex(linkPrologue(fixture.binding))).toBe(fixture.prologue);
    for (const device of [fixture.phone, fixture.computer]) {
      expect(base64(ed25519.getPublicKey(hex(device.signingSeed)))).toBe(device.signingKey);
      expect(toHex(x25519.getPublicKey(hex(device.ephemeralSecret)))).toBe(device.ephemeralPublic);
    }
  });

  it("replays the handshake, both auth messages and every transport message", () => {
    const prologue = hex(fixture.prologue);
    const phone = new NoiseInitiator(prologue, { ephemeral: hex(fixture.phone.ephemeralSecret) });
    const computer = new NoiseResponder(prologue, { ephemeral: hex(fixture.computer.ephemeralSecret) });

    const one = phone.writeMessage1();
    expect(toHex(one)).toBe(fixture.handshake.message1);
    computer.readMessage1(one);
    const two = computer.writeMessage2();
    expect(toHex(two.message)).toBe(fixture.handshake.message2);
    const { transport } = phone.readMessage2(hex(fixture.handshake.message2));
    expect(toHex(transport.handshakeHash)).toBe(fixture.handshake.hash);
    expect(toHex(two.transport.handshakeHash)).toBe(fixture.handshake.hash);

    // The computer's auth: the signed bytes, its signature with the computer's key, and the message as it arrives.
    const computerAuth = fixture.auth.computer;
    expect(toHex(linkAuthMessage("computer", transport.handshakeHash))).toBe(computerAuth.signedBytes);
    const opened = transport.decrypt(hex(computerAuth.ciphertext));
    expect(toHex(opened)).toBe(computerAuth.plaintext);
    const auth = new FrameReader().push(opened)!;
    expect(auth).toEqual(JSON.parse(computerAuth.json));
    expect(auth).toMatchObject({ type: "auth", device: fixture.computer.deviceId, computer: fixture.binding.computerId });
    expect(ed25519.verify(fromBase64(auth.sig as string)!, hex(computerAuth.signedBytes!), fromBase64(fixture.computer.signingKey)!)).toBe(true);

    // The phone's auth: the same bytes and signature (Ed25519 is deterministic), framed and sealed as the phone does.
    const phoneAuth = fixture.auth.phone;
    const signedBytes = linkAuthMessage("phone", transport.handshakeHash);
    expect(toHex(signedBytes)).toBe(phoneAuth.signedBytes);
    const sig = base64(ed25519.sign(signedBytes, hex(fixture.phone.signingSeed)));
    const [plaintext, ...more] = frameObject({ type: "auth", device: fixture.phone.deviceId, sig });
    expect(more).toEqual([]);
    expect(toHex(plaintext!)).toBe(phoneAuth.plaintext);
    expect(toHex(transport.encrypt(plaintext!))).toBe(phoneAuth.ciphertext);

    // Then each direction in order: the phone's messages seal to the fixture's bytes, the computer's open to its JSON.
    const reader = new FrameReader();
    for (const message of fixture.transport) {
      if (message.from === "phone") {
        const [frame, ...rest] = frameObject(JSON.parse(message.json) as object);
        expect(rest).toEqual([]);
        expect(toHex(frame!)).toBe(message.plaintext);
        expect(toHex(transport.encrypt(frame!))).toBe(message.ciphertext);
      } else {
        const frame = transport.decrypt(hex(message.ciphertext));
        expect(toHex(frame)).toBe(message.plaintext);
        expect(reader.push(frame)).toEqual(JSON.parse(message.json));
      }
    }
    expect(transport.counts).toEqual({ sent: 3, received: 4 });
  });

  it("opens a link with the phone's own code from the fixture's frames", async () => {
    const sent: string[] = [];
    const socket: LinkSocket & { readyState: number } = {
      readyState: 0, onopen: null, onerror: null, onclose: null, onmessage: null,
      send: (data) => { sent.push(toHex(data instanceof Uint8Array ? data : new Uint8Array(data))); },
      close: () => { socket.readyState = 3; },
    };
    const deliver = (frame: string) => socket.onmessage?.({ data: hex(frame).buffer } as never);
    const opening = openDeviceLink({
      socket,
      scope: fixture.binding,
      phone: { deviceId: fixture.phone.deviceId, sign: async (message) => ed25519.sign(message, hex(fixture.phone.signingSeed)) },
      computer: { runnerDeviceId: fixture.computer.deviceId, signingKey: fromBase64(fixture.computer.signingKey)! },
      verify: async (key, message, signature) => ed25519.verify(signature, message, key),
      ephemeral: hex(fixture.phone.ephemeralSecret),
      // The handshake fixture predates section 10: its phone `auth` offers no feature.
      offerResume: false,
    });
    socket.readyState = 1;
    socket.onopen?.({} as never);
    expect(sent).toEqual([fixture.handshake.message1]);
    deliver(fixture.handshake.message2);
    deliver(fixture.auth.computer.ciphertext);
    deliver(fixture.transport[0]!.ciphertext);
    const link = await opening;
    expect(sent).toEqual([fixture.handshake.message1, fixture.auth.phone.ciphertext]);
    expect(link.hello).toEqual(readHello(JSON.parse(fixture.transport[0]!.json) as Record<string, unknown>));
    expect(link.hello.direct).toEqual(["ws://192.168.1.20:49152/v1/link"]);
    link.close();
  });
});
