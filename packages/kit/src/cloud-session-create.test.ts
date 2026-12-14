import { expect, it } from "vitest";
import { createCoreClient } from "./core-client";

it("posts a project, title and payer when starting a cloud session", async () => {
  const calls: { url: string; method?: string; body: unknown; key: string | null }[] = [];
  const core = createCoreClient({
    baseUrl: "https://gateway.test",
    fetch: async (input, init) => {
      calls.push({
        url: String(input), method: init?.method, body: JSON.parse(String(init?.body)),
        key: new Headers(init?.headers).get("Idempotency-Key"),
      });
      return Response.json({ id: "cs_1", payer: "plan" }, { status: 201 });
    },
  });
  const session = await core.createCloudSession({
    projectId: "prj_1", agent: "claude", model: "anthropic/model", prompt: "Review the setup", title: "Setup review", payer: "plan",
  }, { idempotencyKey: "start-1" });
  expect(calls).toEqual([{
    url: "https://gateway.test/v1/sessions", method: "POST", key: "start-1",
    body: { projectId: "prj_1", agent: "claude", model: "anthropic/model", prompt: "Review the setup", title: "Setup review", payer: "plan" },
  }]);
  expect(session.payer).toBe("plan");
});
