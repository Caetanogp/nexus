import { expect, it } from "vitest";
import { createCoreClient } from "./core-client";

function clientAnswering(body: unknown) {
  const urls: string[] = [];
  const core = createCoreClient({
    baseUrl: "https://gateway.test",
    fetch: async (input) => {
      urls.push(String(input));
      return Response.json(body);
    },
  });
  return { core, urls };
}

it("reads the first page with no query", async () => {
  const { core, urls } = clientAnswering({ sessions: [], nextCursor: "c_1" });
  await expect(core.cloudSessions()).resolves.toEqual({ sessions: [], nextCursor: "c_1" });
  expect(urls).toEqual(["https://gateway.test/v1/sessions"]);
});

it("sends the cursor and the limit, encoded", async () => {
  const { core, urls } = clientAnswering({ sessions: [], nextCursor: null });
  await core.cloudSessions({ cursor: "a+b/c=", limit: 100 });
  expect(urls).toEqual(["https://gateway.test/v1/sessions?cursor=a%2Bb%2Fc%3D&limit=100"]);
});

it("reads an absent nextCursor from an older Gateway as the last page", async () => {
  const { core } = clientAnswering({ sessions: [{ id: "cs_1" }] });
  await expect(core.cloudSessions({ limit: 50 })).resolves.toEqual({ sessions: [{ id: "cs_1" }], nextCursor: null });
});
