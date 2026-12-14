import { expect, it } from "vitest";
import { createCoreClient } from "./core-client";

it("reads cloud session files with Gateway's field names and the caller's signal", async () => {
  const signal = new AbortController().signal;
  const list = {
    sessionId: "cs_1",
    enabled: true,
    files: [{ id: "fil_1", path: "reports/summary.pdf", size: 52_000, contentType: "application/pdf", createdAt: "2026-11-30T12:00:00Z" }],
  };
  const core = createCoreClient({
    baseUrl: "https://gateway.test",
    fetch: async (input, init) => {
      expect(String(input)).toBe("https://gateway.test/v1/cloud/sessions/cs_1%2Fnext/files");
      expect(init?.method).toBe("GET");
      expect(init?.signal).toBe(signal);
      return Response.json(list);
    },
  });
  expect(await core.cloudSessionFiles("cs_1/next", signal)).toEqual(list);
});

it("reads the list as disabled on a Gateway without session files", async () => {
  const core = createCoreClient({
    baseUrl: "https://gateway.test",
    fetch: async () => Response.json({ error: { message: "Not found" } }, { status: 404 }),
  });
  expect(await core.cloudSessionFiles("cs_1")).toEqual({ sessionId: "cs_1", enabled: false, files: [] });
  await expect(core.cloudSessionFile("cs_1", "fil_1")).rejects.toMatchObject({ status: 404 });
});

it("asks for an uncached link every time a file opens", async () => {
  const signal = new AbortController().signal;
  const urls = ["https://storage.test/signed?token=first", "https://storage.test/signed?token=second"];
  const core = createCoreClient({
    baseUrl: "https://gateway.test",
    fetch: async (input, init) => {
      expect(String(input)).toBe("https://gateway.test/v1/cloud/sessions/cs_1/files/fil_1%2Fnext");
      expect(init?.method).toBe("GET");
      expect(init?.signal).toBe(signal);
      expect(new Headers(init?.headers).get("cache-control")).toContain("no-store");
      return Response.json({ url: urls.shift() });
    },
  });
  expect(await core.cloudSessionFile("cs_1", "fil_1/next", signal)).toEqual({ url: "https://storage.test/signed?token=first" });
  expect(await core.cloudSessionFile("cs_1", "fil_1/next", signal)).toEqual({ url: "https://storage.test/signed?token=second" });
});
