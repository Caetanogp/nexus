import { expect, it } from "vitest";
import { searchCloudRows } from "./session-search";

const rows = [
  { title: "Fix navigation", project: "mobile-app" },
  { title: "Update navigation", project: "docs" },
  { title: "Cloud desktop", project: null },
];

it("finds cloud rows by title or project and matches every word across both", () => {
  expect(searchCloudRows(rows, "nav")).toEqual([rows[0], rows[1]]);
  expect(searchCloudRows(rows, "MOBILE-app")).toEqual([rows[0]]);
  expect(searchCloudRows(rows, "  MOBILE  fix ")).toEqual([rows[0]]);
  expect(searchCloudRows(rows, "desktop")).toEqual([rows[2]]);
  expect(searchCloudRows(rows, "fix docs")).toEqual([]);
  expect(searchCloudRows(rows, "  ")).toEqual([]);
});
