import { expect, it } from "vitest";
import { stripAnsi } from "./ansi";

it("strips colours, cursor controls and terminal hyperlinks while keeping text in order", () => {
  expect(stripAnsi("\x1b[1;32mReady\x1b[0m\r\n\x1b[2K\x1b]8;;https://example.test\x1b\\link\x1b]8;;\x07\tpassed\n"))
    .toBe("Ready\nlink\tpassed\n");
  expect(stripAnsi("\x9b31mfailed\x9b0m\rretry")).toBe("failed\nretry");
  expect(stripAnsi("  plain [text]  ")).toBe("  plain [text]  ");
});
