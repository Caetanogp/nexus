import { expect, it } from "vitest";
import { createCoreClient } from "./core-client";

const PROOF = { "x-nexus-device-id": "dev_phone", "x-nexus-link-proof": "c2ln", "x-nexus-link-issued-at": "2026-12-17T00:00:00Z" };

// Gateway serves an account from its session server only once each phone says it can read it.
it("says what the phone reads from the session server when it opens the socket and when it records consent", async () => {
  const sent: Record<string, string>[] = [];
  const core = createCoreClient({ baseUrl: "https://gateway.test", apiKey: "nx_token", client: "mobile/0.1.5", fetch: async (_url, init) => {
    sent.push(Object.fromEntries(new Headers(init?.headers)));
    return new Response("{}");
  } });
  core.computersLiveConnect(PROOF, (_url, headers) => { sent.push(headers); });
  await core.recordServerConsent(PROOF);
  // A read is not a report of what the phone can do.
  await core.serverSessions(PROOF);
  expect(sent.map((headers) => headers["x-nexus-viewer"])).toEqual(["served-v1", "served-v1", undefined]);
  expect(sent[0]).toMatchObject({ ...PROOF, authorization: "Bearer nx_token", "x-nexus-client": "mobile/0.1.5" });
});
