import { expect, it } from "vitest";
import { cloudFileKind, cloudFileName, cloudFileSize, sortedCloudFiles } from "./cloud-session-files";

it("shows valid files newest first and sorts matching times by path", () => {
  const files = [
    { id: "fil_old", path: "first.txt", createdAt: "2026-11-30T10:00:00Z" },
    { id: "fil_undated", path: "undated.txt" },
    { id: "fil_z", path: "z.txt", createdAt: String(Date.UTC(2026, 10, 30, 12)) },
    { id: "fil_a", path: "a.txt", createdAt: "2026-11-30T07:00:00-05:00" },
    { id: "../other", path: "invalid.txt" },
    { id: "fil_missing_path", path: "" },
  ];
  const sorted = sortedCloudFiles({ files });
  expect(sorted.map(({ id }) => id)).toEqual(["fil_a", "fil_z", "fil_old", "fil_undated"]);
  expect(files[0]?.id).toBe("fil_old");
  expect(sortedCloudFiles({ enabled: false, files })).toEqual([]);
});

it.each([
  [undefined, "0 B"],
  [512, "512 B"],
  [1000, "1.0 KB"],
  [52_000, "52 KB"],
  [1_400_000, "1.4 MB"],
  [1_073_741_824, "1.1 GB"],
])("formats %s bytes as %s", (size, label) => {
  expect(cloudFileSize(size)).toBe(label);
});

it.each([
  ["report", "Application/PDF; charset=binary", "pdf"],
  ["image", "image/png", "image"],
  ["cover.PNG", "application/octet-stream", "image"],
  ["report.PDF", undefined, "pdf"],
  ["literal.pdf", "text/plain", "file"],
  ["data.csv", "text/csv", "file"],
])("uses %s and %s to choose the %s action", (path, contentType, kind) => {
  expect(cloudFileKind({ id: "fil_1", path, contentType })).toBe(kind);
});

it("shows the filename without its output folder", () => {
  expect(cloudFileName("reports/summary.pdf")).toBe("summary.pdf");
});
