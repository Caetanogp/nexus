import { describe, expect, it } from "vitest";
import { keySignIn, readKeySignIn } from "./debug-key-sign-in";

const KEY = "nxk_aaaaaaaaaa";
const me = async () => ({ tenant: { id: "t_1", slug: "acme", kind: "team", name: "Acme" }, user: { id: "u_1", name: "Ann" } }) as never;

describe("debug sign-in with an API key", () => {
  it("signs in to a local test Gateway with a valid key", async () => {
    const seen: string[] = [];
    const saved = await keySignIn({ gateway: "http://127.0.0.1:8080/", key: KEY }, async (gateway, key) => {
      seen.push(`${gateway} ${key}`);
      return me();
    });
    expect(seen).toEqual([`http://127.0.0.1:8080 ${KEY}`]);
    expect(saved).toEqual({ gateway: "http://127.0.0.1:8080", token: KEY, org: "acme", orgName: "Acme", name: "Ann", user: "u_1" });
  });

  it("accepts each loopback name, and keeps a path prefix", () => {
    expect(readKeySignIn({ gateway: "http://localhost:3000", key: KEY }).gateway).toBe("http://localhost:3000");
    expect(readKeySignIn({ gateway: "https://[::1]:8443/gw/", key: KEY }).gateway).toBe("https://[::1]:8443/gw");
  });

  it("refuses a missing URL or key with a clear error", () => {
    expect(() => readKeySignIn({ key: KEY })).toThrow("Missing the test Gateway's URL");
    expect(() => readKeySignIn({ gateway: " ", key: KEY })).toThrow("Missing the test Gateway's URL");
    expect(() => readKeySignIn({ gateway: "http://127.0.0.1:8080" })).toThrow("Missing the API key");
  });

  it("refuses a malformed key or URL", () => {
    for (const key of ["short", "has space inside", 'quote"in', "line\nbreak_123456"]) {
      expect(() => readKeySignIn({ gateway: "http://127.0.0.1:8080", key }), key).toThrow("The API key is malformed.");
    }
    expect(() => readKeySignIn({ gateway: "not a url", key: KEY })).toThrow("URL is malformed");
    expect(() => readKeySignIn({ gateway: "ftp://127.0.0.1", key: KEY })).toThrow("must be http or https");
    expect(() => readKeySignIn({ gateway: "http://u:p@127.0.0.1", key: KEY })).toThrow("no credentials");
    expect(() => readKeySignIn({ gateway: "http://127.0.0.1?x=1", key: KEY })).toThrow("no credentials, query");
  });

  it("refuses a Gateway that is not on this machine", () => {
    for (const gateway of ["https://gateway.example.com", "http://10.0.2.2:8080", "http://192.168.1.5", "http://127.0.0.1.example.com", "http://localhost.example.com", "http://0.0.0.0:8080"]) {
      expect(() => readKeySignIn({ gateway, key: KEY }), gateway).toThrow("Only a test Gateway on this machine");
    }
  });

  it("says so when the Gateway refuses the key, and keeps nothing", async () => {
    await expect(keySignIn({ gateway: "http://127.0.0.1:8080", key: KEY }, async () => { throw new Error("401"); })).rejects.toThrow(
      "The test Gateway refused this API key, or did not answer.",
    );
  });
});
