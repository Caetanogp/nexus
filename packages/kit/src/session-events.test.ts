import { expect, it } from "vitest";
import type { Session, SessionHistoryAdvanced } from "./api";
import { CoreError, createCoreClient } from "./core-client";

// `streamSessionEvents`: Gateway's live events of one cloud session, read in any pieces, and its refusals.

const SESSION = {
  id: "cs_1", repo: "acme/app", agent: "claude", model: null, title: "Fix it", state: "running", lifecycle: "running", threadId: "t_1",
  error: null, startedBy: { kind: "person", id: "usr_1" }, createdAt: "2026-12-01T00:00:00Z", updatedAt: "2026-12-01T00:01:00Z", stoppedAt: null,
  machine: null, fencingToken: 1, runner: null,
} as unknown as Session;
const ADVANCED: SessionHistoryAdvanced = { sessionId: "cs_1", machineId: "cm_1", threadId: "t_1", lastSeq: 12 };

const FRAMES = [
  `event: session\ndata: ${JSON.stringify(SESSION)}\n\n`,
  ": keep-alive\n\n",
  `event: history\ndata: ${JSON.stringify(ADVANCED)}\n\n`,
  `event: session\ndata: ${JSON.stringify({ ...SESSION, lifecycle: "stopped" })}\n\n`,
];

/** A stream whose frames arrive in pieces cut anywhere, as a network delivers them. */
function sse(frames: string[], cut = 9): Response {
  const bytes = new TextEncoder().encode(frames.join(""));
  const body = new ReadableStream<Uint8Array>({
    start(controller) {
      for (let at = 0; at < bytes.length; at += cut) controller.enqueue(bytes.slice(at, at + cut));
      controller.close();
    },
  });
  return new Response(body, { status: 200, headers: { "content-type": "text/event-stream; charset=utf-8" } });
}

const client = (answer: () => Response, seen: string[] = []) => createCoreClient({
  baseUrl: "https://gateway.invalid",
  apiKey: "nxs_token",
  client: "mobile/0.1.0",
  fetch: async (url, init) => {
    seen.push(`${init?.method ?? "GET"} ${String(url)}`);
    return answer();
  },
});

it("follows a session's stream from the last event held, hands on each event, and resolves when it ends", async () => {
  const seen: string[] = [];
  const sessions: Session[] = [];
  const advanced: SessionHistoryAdvanced[] = [];
  let opened = 0;
  const result = await client(() => sse(FRAMES), seen).streamSessionEvents("cs_1", 3, {
    session: (session) => sessions.push(session),
    history: (event) => advanced.push(event),
  }, undefined, () => { opened += 1; });
  expect(result).toBe("closed");
  expect(opened).toBe(1);
  // The keep-alive comment is not an event.
  expect(sessions.map((session) => session.lifecycle)).toEqual(["running", "stopped"]);
  expect(advanced).toEqual([ADVANCED]);
  expect(seen).toEqual(["GET https://gateway.invalid/v1/sessions/cs_1/events?after=3"]);
});

it("rejects a refusal with its status, so an older Gateway's 404 means poll instead", async () => {
  const missing = () => new Response(JSON.stringify({ error: { code: "not_found", message: "Not found" } }), { status: 404, headers: { "content-type": "application/json" } });
  const failure = await client(missing).streamSessionEvents("cs_1", 0, {}).catch((error: unknown) => error);
  expect(failure).toBeInstanceOf(CoreError);
  expect((failure as CoreError).status).toBe(404);
});

it("rejects an answer that is not an event stream", async () => {
  const notStream = () => new Response(JSON.stringify(SESSION), { status: 200, headers: { "content-type": "application/json" } });
  const failure = await client(notStream).streamSessionEvents("cs_1", 0, {}).catch((error: unknown) => error);
  expect((failure as CoreError).status).toBe(502);
});
