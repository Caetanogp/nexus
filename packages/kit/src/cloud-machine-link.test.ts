import { describe, expect, it } from "vitest";
import { createCoreClient } from "./core-client";

describe("a cloud machine's port link", () => {
  it("asks Gateway for a link to the port, with an idempotency key", async () => {
    const calls: { url: string; method?: string; body?: unknown; key: string | null }[] = [];
    const core = createCoreClient({
      baseUrl: "https://gateway.test",
      fetch: async (input, init) => {
        calls.push({ url: String(input), method: init?.method, body: JSON.parse(String(init?.body)), key: new Headers(init?.headers).get("idempotency-key") });
        return Response.json({ url: "https://p-5173.cm_1.nexus.run", expiresAt: null });
      },
    });
    expect(await core.cloudMachineLink("cm_1", { kind: "port", port: 5173 }, "key-1")).toEqual({ url: "https://p-5173.cm_1.nexus.run", expiresAt: null });
    expect(calls).toEqual([{ url: "https://gateway.test/v1/cloud/machines/cm_1/links", method: "POST", body: { kind: "port", port: 5173 }, key: "key-1" }]);
    await core.cloudMachineLink("cm_1", { kind: "port", port: 3000 });
    expect(calls[1]!.key).toMatch(/\S/);
  });
});

describe("a cloud machine's lifecycle", () => {
  it("puts the machine to sleep with an idempotency key and forwards the signal", async () => {
    const signal = new AbortController().signal;
    const keys: (string | null)[] = [];
    const core = createCoreClient({
      baseUrl: "https://gateway.test",
      fetch: async (input, init) => {
        expect(String(input)).toBe("https://gateway.test/v1/cloud/machines/cm%201/sleep");
        expect(init).toMatchObject({ method: "POST", signal });
        expect(init?.body).toBeUndefined();
        keys.push(new Headers(init?.headers).get("idempotency-key"));
        return Response.json({ id: "cm 1", state: "stopping" });
      },
    });

    await expect(core.sleepCloudMachine("cm 1", "sleep-1", signal)).resolves.toEqual({ id: "cm 1", state: "stopping" });
    await core.sleepCloudMachine("cm 1", undefined, signal);
    expect(keys).toEqual(["sleep-1", expect.stringMatching(/\S/)]);
  });

  it("deletes the machine and returns Gateway's receipt", async () => {
    const signal = new AbortController().signal;
    const core = createCoreClient({
      baseUrl: "https://gateway.test",
      fetch: async (input, init) => {
        expect(String(input)).toBe("https://gateway.test/v1/cloud/machines/cm%201");
        expect(init).toMatchObject({ method: "DELETE", signal });
        expect(init?.body).toBeUndefined();
        return Response.json({ id: "cm 1", deleted: true });
      },
    });

    await expect(core.deleteCloudMachine("cm 1", signal)).resolves.toEqual({ id: "cm 1", deleted: true });
  });
});
