import { describe, expect, it } from "vitest";
import { createArtifactsClient } from "./artifacts";
import { CoreError } from "./core-client";
import { NO_PHONE_PUSH, parsePhonePushSettings } from "./notifications";

describe("phone push settings", () => {
  it("reads Gateway's answer", () => {
    expect(parsePhonePushSettings({ available: { ios: true, android: false }, needsYou: true, finished: false })).toEqual({
      available: { ios: true, android: false }, needsYou: true, finished: false,
    });
  });

  it("reads an answer it cannot trust as no push, and a switch it cannot read as unknown", () => {
    expect(parsePhonePushSettings({ available: { ios: "yes", android: 1 }, needsYou: "on" })).toEqual(NO_PHONE_PUSH);
    expect(parsePhonePushSettings({ available: [true], finished: true })).toEqual({ ...NO_PHONE_PUSH, finished: true });
    expect(parsePhonePushSettings(null)).toEqual(NO_PHONE_PUSH);
    expect(parsePhonePushSettings("ok")).toEqual(NO_PHONE_PUSH);
  });

  it("reads an older Gateway's 404 or 503 as no push, puts a change, and passes other failures on", async () => {
    const calls: { method: string; body?: unknown }[] = [];
    let status = 404;
    const client = createArtifactsClient({
      baseUrl: "https://gw.test/",
      apiKey: "nx_test",
      fetch: async (_url, init) => {
        calls.push({ method: init?.method ?? "GET", ...(init?.body ? { body: JSON.parse(String(init.body)) } : {}) });
        const answer = status === 200 ? { available: { ios: true, android: true }, needsYou: false, finished: true } : { error: { message: "no" } };
        return new Response(JSON.stringify(answer), { status });
      },
    });
    expect(await client.phonePushSettings()).toEqual(NO_PHONE_PUSH);
    status = 503;
    expect(await client.phonePushSettings()).toEqual(NO_PHONE_PUSH);
    status = 500;
    await expect(client.phonePushSettings()).rejects.toBeInstanceOf(CoreError);
    status = 200;
    expect((await client.setPhonePushSettings({ needsYou: false })).needsYou).toBe(false);
    expect(calls.at(-1)).toEqual({ method: "PUT", body: { needsYou: false } });
  });
});
