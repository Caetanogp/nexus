import { describe, expect, it } from "vitest";
import { cloudRepoChoices, rememberCloudRepo } from "./cloud-repo-picker";

const repo = (fullName: string) => ({ fullName, private: false });

describe("cloudRepoChoices", () => {
  it("finds all search words in any order and ignores case and extra space", () => {
    expect(cloudRepoChoices(
      [repo("Tools/Cloud-Runner"), repo("Tools/Client"), repo("Examples/Cloud-Runner")],
      ["Tools/Client"],
      "  RUNNER\ttools  ",
    )).toEqual([repo("Tools/Cloud-Runner")]);
  });

  it("puts available recents first and sorts the rest by full name", () => {
    expect(cloudRepoChoices(
      [repo("tools/zebra"), repo("Apex/cache"), repo("tools/agent"), repo("tools/runner")],
      ["tools/runner", "tools/missing", "TOOLS/ZEBRA"],
      " ",
    )).toEqual([repo("tools/runner"), repo("tools/zebra"), repo("Apex/cache"), repo("tools/agent")]);
  });

  it("shows a repository once when the list or recents contain duplicates", () => {
    const linked = { fullName: "Tools/Cloud", private: true };
    expect(cloudRepoChoices(
      [linked, repo("tools/cloud"), repo("tools/client"), repo("tools/client")],
      ["TOOLS/CLOUD", "tools/cloud"],
      "",
    )).toEqual([linked, repo("tools/client")]);
  });
});

describe("rememberCloudRepo", () => {
  it("moves a repeated pick to the front without duplicating it", () => {
    expect(rememberCloudRepo(["tools/agent", "tools/cloud", "tools/client"], "Tools/Cloud"))
      .toEqual(["Tools/Cloud", "tools/agent", "tools/client"]);
  });

  it("keeps the five most recent picks", () => {
    expect(rememberCloudRepo(
      ["tools/agent", "tools/cache", "tools/cloud", "tools/docs", "tools/wiki"],
      "tools/client",
    )).toEqual(["tools/client", "tools/agent", "tools/cache", "tools/cloud", "tools/docs"]);
  });
});
