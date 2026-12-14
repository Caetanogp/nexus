#!/usr/bin/env node
// A fake Gateway for the debug-only API-key sign-in flow (key-sign-in.yaml). It answers the one call that sign-in makes,
// `GET /v1/tenants/me`: the account for the right key, and 401 for any other. Every other path answers 404, never 401,
// so a screen that asks for more does not sign the app out.
//
//   FAKE_GATEWAY_KEY=<key> node fake-gateway.mjs [port]     (default port 8787, on 127.0.0.1 only)
import { createServer } from "node:http";
import { fileURLToPath } from "node:url";

/** The account the fake signs in to. The flow reads the person's name back on Settings. */
export const ACCOUNT = {
  tenant: { id: "t_test", name: "Test Org", slug: "test-org", kind: "company", createdAt: "2026-01-01T00:00:00.000Z" },
  user: { id: "u_test", name: "Maestro Tester", email: "tester@example.com" },
  role: "owner",
};

export function fakeGateway(key) {
  if (!key) throw new Error("fake-gateway: set FAKE_GATEWAY_KEY");
  return createServer((request, response) => {
    const send = (status, body) => {
      response.writeHead(status, { "content-type": "application/json" });
      response.end(JSON.stringify(body));
    };
    const path = new URL(request.url ?? "/", "http://fake").pathname;
    if (request.method === "GET" && path === "/v1/tenants/me") {
      if (request.headers.authorization !== `Bearer ${key}`) return send(401, { error: { code: "unauthorized", message: "invalid API key" } });
      return send(200, ACCOUNT);
    }
    send(404, { error: { code: "not_found", message: `the fake Gateway has no ${request.method} ${path}` } });
  });
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const port = Number(process.argv[2] ?? 8787);
  fakeGateway(process.env.FAKE_GATEWAY_KEY).listen(port, "127.0.0.1", () => console.log(`fake Gateway on http://127.0.0.1:${port}`));
}
