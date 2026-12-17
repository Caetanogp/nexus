/**
 * The contract for a computer request over Gateway's session server: the phone sends the bare operation, and the
 * computer builds the request around it. `fixtures/served-requests.json` holds what this client sends; the desktop's
 * test (`device_link/serve/session_tests.rs`) feeds the same file through its request path.
 */
import { readFileSync } from "node:fs";
import { describe, expect, it, vi } from "vitest";
import { computerRequestPayload, parseComputerPresence } from "./computer-sessions";
import { object } from "./computer-protocol";
import type { ComputerOperation } from "./computer-types";
import { SessionServerClient, type ServerSocket } from "./session-server";

const vector = object(JSON.parse(readFileSync(new URL("./fixtures/computer-v1.json", import.meta.url), "utf8")));
const contract = object(JSON.parse(readFileSync(new URL("./fixtures/served-requests.json", import.meta.url), "utf8")));
const presence = { ...parseComputerPresence(vector.presence), capabilities: ["projects", "start", "settings", "changes"] };
const thread = "0192f3a4-0000-7000-8000-000000000003";

const operations: ComputerOperation[] = [
  { kind: "describeProjects" },
  { kind: "describeBranches", projectId: "p1", revision: "r1" },
  { kind: "startSession", projectId: "p1", revision: "r1", text: "Fix the tests", selection: { via: "nexus", payer: "gateway", model: "claude-opus-5-5", effort: "high" }, baseBranch: "main" },
  { kind: "describeSession", threadId: thread },
  { kind: "updateSession", threadId: thread, revision: "r2", settings: { model: null, effort: "low" } },
  { kind: "readSessionChanges", threadId: thread },
  { kind: "compactSession", threadId: thread },
];

/** The `request` messages this client puts on the socket for `operations`. */
async function sent(): Promise<Record<string, unknown>[]> {
  const messages: Record<string, unknown>[] = [];
  const socket = { readyState: 1, onopen: null, onerror: null, onclose: null, onmessage: null, send: (data: string) => messages.push(JSON.parse(data)), close: () => undefined } as ServerSocket & { onmessage: ((event: never) => void) | null };
  vi.useFakeTimers();
  try {
    const client = new SessionServerClient({ open: () => socket });
    client.start();
    await vi.advanceTimersByTimeAsync(0);
    socket.onmessage?.({ data: JSON.stringify({ type: "hello", computers: [] }) } as never);
    for (const [index, operation] of operations.entries()) {
      const id = `0192f3a4-0000-7000-8000-0000000001${String(index).padStart(2, "0")}`;
      const { payload } = await computerRequestPayload({ scope: presence.scope, computer: presence, operation, sender: { deviceId: "dev_phone", holder: undefined as never }, devices: [], now: presence.issuedAt, online: true, served: true, id });
      void client.request(presence.computerId, payload, { id }).catch(() => undefined);
    }
    client.close();
  } finally {
    vi.useRealTimers();
  }
  return messages.filter((message) => message.type === "request");
}

describe("a computer request over the session server", () => {
  it("carries the bare operation, as the desktop reads it", async () => {
    expect(await sent()).toEqual(contract.requests);
  });
});
