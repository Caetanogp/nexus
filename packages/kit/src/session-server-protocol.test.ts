import { describe, expect, it } from "vitest";
import { gatewayOrigin } from "./link/protocol";
import { isCloudComputer, omittedBytes, omittedText, readComputerChange, readServerComputer, readServerConsent, readServerError, readServerEvents, readServerHello, readServerThread, sessionServerLiveHeaders, sessionServerProofMessage } from "./session-server-protocol";

describe("the session server's proof", () => {
  it("signs the live role over the normalized origin, with no computer", async () => {
    const signed: string[] = [];
    const headers = await sessionServerLiveHeaders({
      gatewayOrigin: gatewayOrigin("HTTPS://Api.Example.com:443/v1"),
      deviceId: "dev_1",
      now: Date.UTC(2026, 11, 16, 10, 0, 0, 900),
      sign: async (message) => {
        signed.push(message);
        return new Uint8Array([1, 2, 3]);
      },
    });
    expect(signed).toEqual(["nexus-session-server-v1\nlive\nhttps://api.example.com\n\ndev_1\n2026-12-16T10:00:00Z"]);
    expect(headers).toEqual({ "x-nexus-device-id": "dev_1", "x-nexus-link-proof": "AQID", "x-nexus-link-issued-at": "2026-12-16T10:00:00Z" });
  });

  it("names the computer only for the serve role", () => {
    expect(sessionServerProofMessage({ role: "serve", gatewayOrigin: "https://gw.example", computerId: "mac", deviceId: "d", issuedAt: "t" })).toBe("nexus-session-server-v1\nserve\nhttps://gw.example\nmac\nd\nt");
  });
});

describe("readServerConsent", () => {
  it("reads Gateway's record, and nothing from an answer without endToEnd", () => {
    expect(readServerConsent({ acceptedAt: 1_700_000_000_000, endToEnd: false })).toEqual({ acceptedAt: 1_700_000_000_000, endToEnd: false });
    expect(readServerConsent({ acceptedAt: null, endToEnd: true })).toEqual({ acceptedAt: null, endToEnd: true });
    // An unknown end-to-end state must not let the phone ask: the account may be sealed.
    expect(readServerConsent({ acceptedAt: null })).toBeUndefined();
    expect(readServerConsent({ acceptedAt: "soon", endToEnd: false })).toBeUndefined();
  });
});

describe("the session server's messages", () => {
  it("reads a hello, dropping computers without an id or a state", () => {
    expect(readServerHello({ serverTime: "2026-12-16T10:00:00Z", features: ["x", 3], computers: [{ computerId: "a", name: "A", online: true, since: 5 }, { name: "B", online: true }, { computerId: "c" }] }))
      .toEqual({ serverTime: Date.UTC(2026, 11, 16, 10), features: ["x"], computers: [{ computerId: "a", name: "A", online: true, since: 5 }] });
  });

  it("reads a thread only with its ids and a whole lastSeq", () => {
    expect(readServerThread({ type: "thread", computerId: "a", sessionId: "s", lastSeq: -1, title: 4, model: "m" })).toEqual({ computerId: "a", sessionId: "s", lastSeq: -1, model: "m" });
    expect(readServerThread({ computerId: "a", sessionId: "s", lastSeq: 1.5 })).toBeUndefined();
  });

  it("reads a cloud machine as a computer with its kind, and leaves a computer's kind out", () => {
    const hello = readServerHello({ features: [], computers: [{ computerId: "cm_01HZX", name: "Cloud", online: true, kind: "cloud" }, { computerId: "7f9c2ba4-e88f-4c1a-9f6e-2d0b1c3a4e5f", name: "Mac", online: false, kind: 3 }] });
    expect(hello.computers).toEqual([
      { computerId: "cm_01HZX", name: "Cloud", online: true, kind: "cloud" },
      { computerId: "7f9c2ba4-e88f-4c1a-9f6e-2d0b1c3a4e5f", name: "Mac", online: false },
    ]);
    expect(hello.computers.map(isCloudComputer)).toEqual([true, false]);
    expect(isCloudComputer(undefined)).toBe(false);
    expect(readServerComputer({ computerId: "cm_1", online: false, kind: "" })).toEqual({ computerId: "cm_1", name: "", online: false });
    expect(readComputerChange({ type: "computer", computerId: "cm_1", online: false, kind: "cloud" })).toEqual({ computerId: "cm_1", online: false, kind: "cloud" });
    expect(readComputerChange({ type: "computer", computerId: "cm_1", online: true })).toEqual({ computerId: "cm_1", online: true });
  });

  it("reads a cloud session's thread, events and errors under its cm_ and cs_ ids", () => {
    const thread = readServerThread({ type: "thread", computerId: "cm_01HZX", sessionId: "cs_01HZY", lastSeq: 12, status: "idle", archived: false, title: "Fix the build", projectName: "acme/api", agent: "claude", model: "m", origin: { kind: "cloud", machineId: "cm_01HZX" }, createdAt: 1, updatedAt: "2026-12-16T10:00:00Z" });
    expect(thread).toMatchObject({ computerId: "cm_01HZX", sessionId: "cs_01HZY", lastSeq: 12, status: "idle", archived: false, projectName: "acme/api", origin: { kind: "cloud", machineId: "cm_01HZX" }, updatedAt: Date.UTC(2026, 11, 16, 10) });
    expect(readServerEvents({ type: "events", computerId: "cm_01HZX", sessionId: "cs_01HZY", events: [{ seq: 0, at: 1, kind: "message" }] })).toMatchObject({ computerId: "cm_01HZX", sessionId: "cs_01HZY", events: [{ seq: 0 }] });
    expect(readServerError({ type: "error", id: "c1", computerId: "cm_01HZX", sessionId: "cs_01HZY", code: "session_server_invalid" })).toEqual({ id: "c1", computerId: "cm_01HZX", sessionId: "cs_01HZY", code: "session_server_invalid" });
  });

  it("finds a too-large placeholder as the event or inside it, and says its size", () => {
    expect(omittedBytes({ seq: 4, kind: "omitted", reason: "too_large", bytes: 300_000 })).toBe(300_000);
    expect(omittedBytes({ seq: 4, at: 1, event: { kind: "omitted", reason: "too_large", bytes: 2048 } })).toBe(2048);
    expect(omittedBytes({ seq: 4, event: { kind: "message" } })).toBeUndefined();
    expect(omittedText(300_000)).toBe("This message was too large to sync (293 KB)");
    expect(omittedText(10)).toBe("This message was too large to sync (1 KB)");
  });
});
