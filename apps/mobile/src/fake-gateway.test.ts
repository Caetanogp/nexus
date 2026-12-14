import type { AddressInfo } from "node:net";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { createCoreClient } from "@nexus/kit";
import { keySignIn } from "./debug-key-sign-in";
// @ts-expect-error: a plain .mjs script, with no types.
import { fakeGateway } from "../.maestro/test-gateway/fake-gateway.mjs";

// The fake Gateway that the Maestro key sign-in flow runs against: the app's own sign-in code accepts it with the right
// key and refuses it with any other, so the flow's pass means the app's call reached it.
describe("the fake Gateway of the key sign-in flow", () => {
  const KEY = "nxk_aaaaaaaaaa";
  let server: ReturnType<typeof fakeGateway>;
  let base = "";
  const me = (gateway: string, key: string) => createCoreClient({ baseUrl: gateway, apiKey: key, client: "test" }).me();
  beforeAll(async () => {
    server = fakeGateway(KEY);
    await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
    base = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
  });
  afterAll(() => new Promise<void>((resolve) => server.close(() => resolve())));

  it("signs in with the right key", async () => {
    expect(await keySignIn({ gateway: base, key: KEY }, me)).toEqual({ gateway: base, token: KEY, org: "test-org", orgName: "Test Org", name: "Maestro Tester", user: "u_test" });
  });

  it("refuses any other key", async () => {
    await expect(keySignIn({ gateway: base, key: "nxk_bbbbbbbbbb" }, me)).rejects.toThrow("refused this API key");
  });

  it("answers 404, never 401, on any other path", async () => {
    const response = await fetch(`${base}/v1/anything`, { headers: { authorization: `Bearer ${KEY}` } });
    expect(response.status).toBe(404);
  });

  it("will not start without a key", () => {
    expect(() => fakeGateway("")).toThrow("FAKE_GATEWAY_KEY");
  });
});
